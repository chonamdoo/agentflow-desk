use crate::theme::{border, component_size, dim};
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{
    render_fill_column, render_fill_column_compact, render_fill_column_dense,
    render_row_title_semibold, render_surface_card_column, render_wrap_row_between,
    render_wrap_row_between_fit,
};
use desk_ui_kit::lang_format;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use desk_protocol::{
    AUTOMATION_EVENT_KINDS, AUTOMATION_OVERLAP_POLICIES, AutomationEventFilter,
    AutomationGuardsConfig, AutomationQuietHours, AutomationRecord, AutomationRunRecord,
    AutomationTriagePolicy, Capabilities, CapabilityId, CreateAutomationRequest,
    DEFAULT_AUTOMATION_EVENT, DeskClient, ProjectAutomationSettings, RunAutomationOutcome,
    UpdateAutomationRequest, canonical_automation_event_name, event_filter_fields,
    format_comma_filter_list, is_capability_available, is_valid_hhmm, parse_comma_filter_list,
};
use gpui::{
    App, Bounds, ClipboardItem, ContentMask, Context, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled,
    TextRun, UTF16Selection, UnderlineStyle, Window, div, prelude::*, px, rgb, rgba, size,
};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::automation_files::{
    SavedAutomations, import_result, is_absolute_zip_path, save_automations_gated,
    saved_file_payload,
};
use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, panel_border,
    primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::nara::{
    NaraCalItem, NaraFlowStep, PartState, nara_cal_with_slots, nara_flow,
};
use crate::ui_components::{
    ChildLayoutProbe, probe_div_children, render_centered_block_scroll_viewport,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AutomationsTab {
    #[default]
    List,
    Runs,
    ImportExport,
}

impl AutomationsTab {
    pub const ALL: [Self; 3] = [Self::List, Self::Runs, Self::ImportExport];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::List => lang.text("자동화 목록", "Automations"),
            Self::Runs => lang.text("실행 이력", "Run history"),
            Self::ImportExport => lang.text("내보내기 · 가져오기", "Export · Import"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TriggerKindFilter {
    #[default]
    All,
    Cron,
    Event,
    Manual,
}

impl TriggerKindFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Cron, Self::Event, Self::Manual];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::All => lang.text("전체", "All"),
            Self::Cron => lang.text("예약(Cron)", "Schedule (Cron)"),
            Self::Event => lang.text("이벤트", "Event"),
            Self::Manual => lang.text("수동", "Manual"),
        }
    }

    pub fn matches(self, trigger: &Value) -> bool {
        if self == Self::All {
            return true;
        }
        let kind = trigger
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("manual")
            .to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::Cron => kind == "cron",
            Self::Event => kind == "event",
            Self::Manual => kind == "manual",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunStatusFilter {
    #[default]
    All,
    Running,
    Queued,
    Skipped,
    Failed,
}

impl RunStatusFilter {
    pub const ALL: [Self; 5] = [
        Self::All,
        Self::Running,
        Self::Queued,
        Self::Skipped,
        Self::Failed,
    ];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::All => lang.text("전체", "All"),
            Self::Running => lang.text("실행 중", "Running"),
            Self::Queued => lang.text("대기 중", "Queued"),
            Self::Skipped => lang.text("건너뜀", "Skipped"),
            Self::Failed => lang.text("실패", "Failed"),
        }
    }

    pub fn matches(self, status: &str) -> bool {
        let s = status.trim().to_ascii_lowercase();
        match self {
            Self::All => true,
            Self::Running => s == "running",
            Self::Queued => s == "queued",
            Self::Skipped => s == "skipped",
            Self::Failed => s == "failed" || s == "cancelled",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ActionKind {
    Prompt,
    StartSession,
    MessagePm,
    Triage,
}

impl ActionKind {
    pub const ALL: [Self; 4] = [
        Self::Prompt,
        Self::StartSession,
        Self::MessagePm,
        Self::Triage,
    ];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Prompt => lang.text("프롬프트", "Prompt"),
            Self::StartSession => lang.text("세션 시작", "Start session"),
            Self::MessagePm => lang.text("PM 메시지", "Message PM"),
            Self::Triage => lang.text("이슈 분류", "Issue triage"),
        }
    }

    pub fn from_action(action: &Value) -> Option<Self> {
        match action.get("type").and_then(Value::as_str) {
            None | Some("prompt") => Some(Self::Prompt),
            Some("start_session") => Some(Self::StartSession),
            Some("message_pm") => Some(Self::MessagePm),
            Some("triage") => Some(Self::Triage),
            _ => None,
        }
    }

    pub fn takes_prompt(self) -> bool {
        matches!(self, Self::Prompt | Self::StartSession)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AutoField {
    Name,
    Description,
    Cron,
    Prompt,
    Message,
    Instructions,
    FilterLabels,
    FilterAuthors,
    FilterBranches,
    GuardMaxConcurrent,
    GuardMaxPerDay,
    GuardQuietStart,
    GuardQuietEnd,
    ImportJson,
}

const AUTO_FIELD_COUNT: usize = 14;

fn parse_run_automation_value(
    val: Value,
    lang: NaraDisplayLang,
) -> Result<RunAutomationOutcome, String> {
    if let Ok(outcome) = serde_json::from_value::<RunAutomationOutcome>(val.clone()) {
        return Ok(outcome);
    }
    let run = serde_json::from_value::<AutomationRunRecord>(val).map_err(|err| {
        lang_format!(
            lang,
            "실행 응답 해석 실패: {err}",
            "Couldn't read the run response: {err}"
        )
    })?;
    let session_id = run.session_id.clone();
    Ok(RunAutomationOutcome::Started { run, session_id })
}

const ACTION_KIND: &str = "동작 종류";
const ACTION_KIND_EN: &str = "Action type";
const DELETED_NOTICE: &str = "자동화가 삭제되어 목록을 새로 고쳤습니다.";
const DELETED_NOTICE_EN: &str = "The automation was deleted, so the list was refreshed.";

fn is_not_found_error(err: &desk_protocol::DeskError) -> bool {
    matches!(
        err,
        desk_protocol::DeskError::HttpStatus { status: 404, .. }
    )
}

fn format_upcoming_entry_label(item: &Value, lang: NaraDisplayLang) -> (String, String, bool) {
    let name = item
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .or_else(|| item.get("automationId").and_then(Value::as_str))
        .unwrap_or(lang.text("자동화", "Automation"))
        .to_string();
    let at = item
        .get("at")
        .and_then(Value::as_str)
        .unwrap_or(lang.text("예정 시각 미상", "Time unknown"))
        .to_string();
    let skipped = item
        .get("skipped")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    (name, at, skipped)
}

const DEFAULT_CRON: &str = "0 9 * * 1-5";
const DEFAULT_QUIET_START: &str = "22:00";
const DEFAULT_QUIET_END: &str = "07:00";
const CRON_KEYS: [&str; 2] = ["cron", "expression"];
const PROMPT_KEYS: [&str; 4] = ["prompt", "text", "message", "command"];

fn upcoming_allowed(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::AutomationsUpcoming)
}

fn extended_guards_allowed(caps: Option<&Capabilities>) -> bool {
    is_capability_available(caps, CapabilityId::AutomationsExtendedGuards)
}

fn event_label(event: &str, lang: NaraDisplayLang) -> &'static str {
    match canonical_automation_event_name(event) {
        "session.finished" => lang.text("세션이 작업을 마쳤을 때", "When a session finishes"),
        "session.failed" => lang.text("세션이 실패했을 때", "When a session fails"),
        "session.needs_input" => lang.text(
            "세션이 내 답을 기다릴 때",
            "When a session waits for my answer",
        ),
        "session.pr_feedback" => lang.text(
            "세션의 PR에 수정이 필요할 때",
            "When a session's PR needs changes",
        ),
        "pr.opened" => lang.text("PR이 열렸을 때", "When a PR is opened"),
        "pr.merged" => lang.text("PR이 병합됐을 때", "When a PR is merged"),
        "pr.checks_failed" => lang.text("PR 검사가 실패했을 때", "When PR checks fail"),
        "pr.review_requested" => {
            lang.text("PR 리뷰를 요청받았을 때", "When a PR review is requested")
        }
        "issue.opened" => lang.text("이슈가 열렸을 때", "When an issue is opened"),
        "issue.labeled" => lang.text("이슈에 라벨이 붙었을 때", "When an issue is labeled"),
        "issue.commented" => lang.text("이슈에 댓글이 달렸을 때", "When an issue gets a comment"),
        _ => lang.text("기타 이벤트", "Other event"),
    }
}

fn overlap_policy_label(policy: &str, lang: NaraDisplayLang) -> &'static str {
    match policy {
        "skip-if-running" => lang.text("실행 중이면 건너뜀", "Skip if already running"),
        "queue" => lang.text("대기열에 추가", "Add to queue"),
        "run-anyway" => lang.text("함께 실행", "Run alongside"),
        _ => lang.text("실행 중이면 건너뜀", "Skip if already running"),
    }
}

fn filter_field_label(key: &str, lang: NaraDisplayLang) -> &'static str {
    match key {
        "labels" => lang.text(
            "라벨 필터 (쉼표 구분, 예: bug, ready)",
            "Label filter (comma separated, e.g. bug, ready)",
        ),
        "authors" => lang.text(
            "작성자 필터 (쉼표 구분, 예: alice, bob)",
            "Author filter (comma separated, e.g. alice, bob)",
        ),
        "branches" => lang.text(
            "브랜치 필터 (쉼표 구분, 예: main, release)",
            "Branch filter (comma separated, e.g. main, release)",
        ),
        _ => lang.text("필터", "Filter"),
    }
}

fn filter_field_for_key(key: &str) -> Option<AutoField> {
    match key {
        "labels" => Some(AutoField::FilterLabels),
        "authors" => Some(AutoField::FilterAuthors),
        "branches" => Some(AutoField::FilterBranches),
        _ => None,
    }
}

fn set_composer(buf: &mut ComposerBuffer, value: &str) {
    *buf = ComposerBuffer::new();
    if !value.is_empty() {
        buf.replace_text_in_range(None, value);
    }
}

fn was_typed(field: &str, stored: &str) -> bool {
    if field == stored {
        return false;
    }
    let mut untouched = ComposerBuffer::new();
    set_composer(&mut untouched, stored);
    field != untouched.text()
}

/// Parses an automation import JSON payload supporting single objects, arrays, or `{ automations: [...] }`.
pub fn parse_import_automations_payload(
    raw: &str,
    lang: NaraDisplayLang,
) -> Result<Vec<CreateAutomationRequest>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(lang
            .text("가져올 JSON을 입력해 주세요.", "Enter the JSON to import.")
            .to_string());
    }
    let val: Value = serde_json::from_str(trimmed)
        .map_err(|e| lang_format!(lang, "JSON 구문 오류: {e}", "JSON syntax error: {e}"))?;
    let items: Vec<Value> = if let Some(arr) = val.as_array() {
        arr.clone()
    } else if let Some(arr) = val.get("automations").and_then(Value::as_array) {
        arr.clone()
    } else if val.is_object() {
        vec![val]
    } else {
        return Err(lang
            .text(
                "JSON 객체 또는 배열 형식이어야 합니다.",
                "The JSON must be an object or an array.",
            )
            .to_string());
    };
    if items.is_empty() {
        return Err(lang
            .text(
                "가져올 자동화 항목이 없습니다.",
                "There are no automations to import.",
            )
            .to_string());
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let name = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                lang.text(
                    "각 자동화에는 name 필드가 필요합니다.",
                    "Every automation needs a name field.",
                )
                .to_string()
            })?
            .to_string();
        out.push(CreateAutomationRequest {
            name,
            description: item
                .get("description")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            enabled: item
                .get("enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            trigger: item
                .get("trigger")
                .cloned()
                .unwrap_or_else(|| json!({ "type": "manual" })),
            action: item.get("action").cloned().unwrap_or_else(|| json!({})),
            target: item.get("target").cloned().unwrap_or_else(|| json!({})),
            guards: item.get("guards").cloned().unwrap_or_else(|| json!({})),
            work_key: item
                .get("workKey")
                .and_then(Value::as_str)
                .map(ToString::to_string),
        });
    }
    Ok(out)
}

/// Formats a trigger specification into a concise Korean summary badge string.
pub fn format_trigger_summary(trigger: &Value, lang: NaraDisplayLang) -> String {
    let kind = trigger
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("manual");
    match kind {
        "cron" => {
            let expr = trigger
                .get("cron")
                .or_else(|| trigger.get("expression"))
                .and_then(Value::as_str)
                .unwrap_or("* * * * *");
            lang_format!(lang, "예약 · {expr}", "Schedule · {expr}")
        }
        "event" => {
            let ev = trigger
                .get("event")
                .and_then(Value::as_str)
                .map(canonical_automation_event_name)
                .unwrap_or("event");
            let filter_count = AutomationEventFilter::from_trigger_value(trigger).active_count(ev);
            if filter_count > 0 {
                lang_format!(
                    lang,
                    "이벤트 · {ev} (필터 {filter_count}개)",
                    "Event · {ev} ({filter_count} filters)"
                )
            } else {
                lang_format!(lang, "이벤트 · {ev}", "Event · {ev}")
            }
        }
        _ => lang.text("수동 실행", "Manual run").to_string(),
    }
}

fn trigger_kind(trigger: &Value) -> Option<TriggerKindFilter> {
    let kind = trigger
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("manual");
    [
        ("manual", TriggerKindFilter::Manual),
        ("cron", TriggerKindFilter::Cron),
        ("event", TriggerKindFilter::Event),
    ]
    .into_iter()
    .find(|(name, _)| kind.eq_ignore_ascii_case(name))
    .map(|(_, kind)| kind)
}

fn new_trigger(kind: TriggerKindFilter, cron: &str, event: &str) -> Value {
    match kind {
        TriggerKindFilter::Cron => json!({
            "type": "cron",
            "cron": cron,
        }),
        TriggerKindFilter::Event => json!({
            "type": "event",
            "event": canonical_automation_event_name(event),
        }),
        _ => json!({ "type": "manual" }),
    }
}

fn first_text_key<'a>(value: &Value, keys: &[&'a str]) -> Option<&'a str> {
    keys.iter().copied().find(|key| {
        value
            .get(key)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.trim().is_empty())
    })
}

fn cron_text(trigger: &Value) -> Option<&str> {
    let key = first_text_key(trigger, &CRON_KEYS)?;
    trigger.get(key).and_then(Value::as_str)
}

fn takes_prompt(action: &Value) -> bool {
    ActionKind::from_action(action).is_some_and(ActionKind::takes_prompt)
}

fn message_text(action: &Value) -> Option<&str> {
    action.get("message").and_then(Value::as_str)
}

fn instructions_text(action: &Value) -> Option<&str> {
    action.get("instructions").and_then(Value::as_str)
}

fn with_message(action: &Value, message: &str) -> Value {
    let mut next = if action.is_object() {
        action.clone()
    } else {
        json!({ "type": "message_pm" })
    };
    next["type"] = json!("message_pm");
    next["message"] = json!(message);
    next
}

fn with_triage(action: &Value, instructions: &str, policy: &AutomationTriagePolicy) -> Value {
    let mut obj = action.as_object().cloned().unwrap_or_default();
    obj.insert("type".to_string(), json!("triage"));
    if instructions.is_empty() {
        obj.remove("instructions");
    } else {
        obj.insert("instructions".to_string(), json!(instructions));
    }
    policy.apply_to_policy_object(&mut obj);
    Value::Object(obj)
}

fn prompt_key(action: &Value) -> &'static str {
    first_text_key(action, &PROMPT_KEYS).unwrap_or(PROMPT_KEYS[0])
}

fn prompt_text(action: &Value) -> Option<&str> {
    action.get(prompt_key(action)).and_then(Value::as_str)
}

fn with_cron(trigger: &Value, cron: &str) -> Value {
    let mut next = trigger.clone();
    let known: Vec<&str> = CRON_KEYS
        .into_iter()
        .filter(|key| trigger.get(key).is_some())
        .collect();
    for key in if known.is_empty() {
        vec![CRON_KEYS[0]]
    } else {
        known
    } {
        next[key] = json!(cron);
    }
    next
}

fn with_prompt(action: &Value, prompt: &str) -> Value {
    let mut next = if action.is_object() {
        action.clone()
    } else {
        json!({ "type": "prompt" })
    };
    next[prompt_key(action)] = json!(prompt);
    next
}

fn kept_label(key: &str, lang: NaraDisplayLang) -> &str {
    match key {
        "type" => lang.text("종류", "Type"),
        "event" => lang.text("이벤트", "Event"),
        "filter" => lang.text("필터", "Filter"),
        "timezone" => lang.text("시간대", "Time zone"),
        "message" => lang.text("메시지", "Message"),
        "instructions" => lang.text("지시", "Instructions"),
        "policy" => lang.text("정책", "Policy"),
        "title" => lang.text("제목", "Title"),
        "provider" => lang.text("프로바이더", "Provider"),
        "model" => lang.text("모델", "Model"),
        "effort" => lang.text("추론 강도", "Reasoning effort"),
        "autonomy" => lang.text("권한", "Permission"),
        "projectId" => lang.text("프로젝트", "Project"),
        "overlapPolicy" => lang.text("겹칠 때", "When overlapping"),
        "maxConcurrent" => lang.text("동시 실행", "Concurrent runs"),
        "maxPerDay" => lang.text("하루 최대", "Daily maximum"),
        "quietHours" => lang.text("조용한 시간", "Quiet hours"),
        "catchUpMissed" => lang.text("놓친 실행 보충", "Catch up missed runs"),
        other => other,
    }
}

fn kept_values(value: &Value, editable: &[&str], lang: NaraDisplayLang) -> String {
    let Some(fields) = value.as_object() else {
        return String::new();
    };
    fields
        .iter()
        .filter(|(key, value)| !editable.contains(&key.as_str()) && !value.is_null())
        .map(|(key, value)| {
            let label = kept_label(key, lang);
            match value.as_str() {
                Some(text) => format!("{label}: {text}"),
                None => format!("{label}: {value}"),
            }
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

#[derive(Debug, Clone, PartialEq)]
struct AutomationDraft {
    name: String,
    description: String,
    enabled: bool,
    kind: Option<TriggerKindFilter>,
    cron: String,
    event: String,
    filter_labels: String,
    filter_authors: String,
    filter_branches: String,
    action_kind: Option<ActionKind>,
    prompt: String,
    message: String,
    instructions: String,
    triage_comment: bool,
    triage_close_rejected: bool,
    triage_auto_start: bool,
    overlap_policy: String,
    guard_max_concurrent: String,
    guard_max_per_day: String,
    guard_quiet_enabled: bool,
    guard_quiet_start: String,
    guard_quiet_end: String,
    guard_catch_up_missed: bool,
}

impl AutomationDraft {
    fn of(auto: &AutomationRecord) -> Self {
        let raw_event = auto
            .trigger
            .get("event")
            .and_then(Value::as_str)
            .unwrap_or(DEFAULT_AUTOMATION_EVENT);
        let event = canonical_automation_event_name(raw_event).to_string();
        let filter = AutomationEventFilter::from_trigger_value(&auto.trigger);
        let action_kind = ActionKind::from_action(&auto.action);
        let triage = AutomationTriagePolicy::from_action_value(&auto.action);
        let guards = AutomationGuardsConfig::from_value(&auto.guards);
        let (guard_quiet_enabled, guard_quiet_start, guard_quiet_end) = match guards.quiet_hours {
            Some(q) => (true, q.start, q.end),
            None => (
                false,
                DEFAULT_QUIET_START.to_string(),
                DEFAULT_QUIET_END.to_string(),
            ),
        };
        Self {
            name: auto.name.clone(),
            description: auto.description.clone().unwrap_or_default(),
            enabled: auto.enabled,
            kind: trigger_kind(&auto.trigger),
            cron: cron_text(&auto.trigger).unwrap_or(DEFAULT_CRON).to_string(),
            event,
            filter_labels: format_comma_filter_list(&filter.labels),
            filter_authors: format_comma_filter_list(&filter.authors),
            filter_branches: format_comma_filter_list(&filter.branches),
            action_kind,
            prompt: if action_kind.is_some_and(ActionKind::takes_prompt) {
                prompt_text(&auto.action).unwrap_or_default().to_string()
            } else {
                String::new()
            },
            message: if action_kind == Some(ActionKind::MessagePm) {
                message_text(&auto.action).unwrap_or_default().to_string()
            } else {
                String::new()
            },
            instructions: if action_kind == Some(ActionKind::Triage) {
                instructions_text(&auto.action)
                    .unwrap_or_default()
                    .to_string()
            } else {
                String::new()
            },
            triage_comment: triage.comment,
            triage_close_rejected: triage.close_rejected,
            triage_auto_start: triage.auto_start,
            overlap_policy: guards.overlap_policy,
            guard_max_concurrent: guards
                .max_concurrent
                .map(|n| n.to_string())
                .unwrap_or_default(),
            guard_max_per_day: guards
                .max_per_day
                .map(|n| n.to_string())
                .unwrap_or_default(),
            guard_quiet_enabled,
            guard_quiet_start,
            guard_quiet_end,
            guard_catch_up_missed: guards.catch_up_missed,
        }
    }

    fn event_filter(&self) -> AutomationEventFilter {
        AutomationEventFilter {
            labels: parse_comma_filter_list(&self.filter_labels),
            authors: parse_comma_filter_list(&self.filter_authors),
            branches: parse_comma_filter_list(&self.filter_branches),
        }
    }

    fn triage_policy(&self) -> AutomationTriagePolicy {
        AutomationTriagePolicy {
            comment: self.triage_comment,
            close_rejected: self.triage_close_rejected,
            auto_start: self.triage_auto_start,
        }
    }

    fn parse_guards_config(
        &self,
        base_guards: &Value,
        extended_guards: bool,
        lang: NaraDisplayLang,
    ) -> Result<AutomationGuardsConfig, String> {
        let mut cfg = AutomationGuardsConfig::from_value(base_guards);
        cfg.overlap_policy = self.overlap_policy.clone();
        if extended_guards {
            let max_conc = self.guard_max_concurrent.trim();
            cfg.max_concurrent = if max_conc.is_empty() {
                None
            } else {
                let n = max_conc.parse::<u64>().map_err(|_| {
                    lang.text(
                        "동시 실행 상한은 1 이상의 정수여야 합니다.",
                        "The concurrent run limit must be a whole number of 1 or more.",
                    )
                    .to_string()
                })?;
                if n < 1 {
                    return Err(lang
                        .text(
                            "동시 실행 상한은 1 이상의 정수여야 합니다.",
                            "The concurrent run limit must be a whole number of 1 or more.",
                        )
                        .to_string());
                }
                Some(n)
            };
            let max_day = self.guard_max_per_day.trim();
            cfg.max_per_day = if max_day.is_empty() {
                None
            } else {
                let n = max_day.parse::<u64>().map_err(|_| {
                    lang.text(
                        "하루 최대 실행 수는 1 이상의 정수여야 합니다.",
                        "The daily run limit must be a whole number of 1 or more.",
                    )
                    .to_string()
                })?;
                if n < 1 {
                    return Err(lang
                        .text(
                            "하루 최대 실행 수는 1 이상의 정수여야 합니다.",
                            "The daily run limit must be a whole number of 1 or more.",
                        )
                        .to_string());
                }
                Some(n)
            };
            cfg.quiet_hours = if self.guard_quiet_enabled {
                let start = self.guard_quiet_start.trim();
                let end = self.guard_quiet_end.trim();
                if !is_valid_hhmm(start) || !is_valid_hhmm(end) {
                    return Err(lang
                        .text(
                            "조용한 시간은 HH:MM 형식(00:00~23:59)이어야 합니다.",
                            "Quiet hours must use the HH:MM format (00:00–23:59).",
                        )
                        .to_string());
                }
                let tz = cfg.quiet_hours.and_then(|q| q.timezone);
                Some(AutomationQuietHours {
                    start: start.to_string(),
                    end: end.to_string(),
                    timezone: tz,
                })
            } else {
                None
            };
            cfg.catch_up_missed = self.guard_catch_up_missed;
        }
        cfg.validate_for_scope(extended_guards)?;
        Ok(cfg)
    }

    fn guards_touched(&self, before: &Self, extended_guards: bool) -> bool {
        if self.overlap_policy != before.overlap_policy {
            return true;
        }
        if !extended_guards {
            return false;
        }
        was_typed(&self.guard_max_concurrent, &before.guard_max_concurrent)
            || was_typed(&self.guard_max_per_day, &before.guard_max_per_day)
            || self.guard_quiet_enabled != before.guard_quiet_enabled
            || (self.guard_quiet_enabled
                && (was_typed(&self.guard_quiet_start, &before.guard_quiet_start)
                    || was_typed(&self.guard_quiet_end, &before.guard_quiet_end)))
            || self.guard_catch_up_missed != before.guard_catch_up_missed
    }

    fn guards_touched_for_create(&self, extended_guards: bool) -> bool {
        self.overlap_policy != "skip-if-running"
            || (extended_guards
                && (!self.guard_max_concurrent.trim().is_empty()
                    || !self.guard_max_per_day.trim().is_empty()
                    || self.guard_quiet_enabled
                    || self.guard_catch_up_missed))
    }

    fn event_filters_touched(&self, before: &Self) -> bool {
        was_typed(&self.filter_labels, &before.filter_labels)
            || was_typed(&self.filter_authors, &before.filter_authors)
            || was_typed(&self.filter_branches, &before.filter_branches)
    }

    fn build_event_trigger(&self, base_trigger: &Value) -> Value {
        self.event_filter()
            .apply_to_trigger(base_trigger, &self.event)
    }

    fn build_action_from_kind(&self, kind: ActionKind) -> Value {
        match kind {
            ActionKind::Prompt => json!({
                "type": "prompt",
                "prompt": self.prompt.trim(),
            }),
            ActionKind::StartSession => json!({
                "type": "start_session",
                "prompt": self.prompt.trim(),
            }),
            ActionKind::MessagePm => json!({
                "type": "message_pm",
                "message": self.message.trim(),
            }),
            ActionKind::Triage => with_triage(
                &json!({ "type": "triage" }),
                self.instructions.trim(),
                &self.triage_policy(),
            ),
        }
    }

    fn validate_for_save(
        &self,
        base: Option<&AutomationRecord>,
        extended_guards: bool,
        lang: NaraDisplayLang,
    ) -> Result<(), String> {
        if self.name.trim().is_empty() {
            return Err(lang
                .text("자동화 이름을 입력해 주세요.", "Enter an automation name.")
                .to_string());
        }
        let before = base.map(Self::of);
        let trigger_or_action_changed = before
            .as_ref()
            .is_none_or(|b| self.kind != b.kind || self.action_kind != b.action_kind);
        if trigger_or_action_changed
            && self.action_kind == Some(ActionKind::Triage)
            && self.kind != Some(TriggerKindFilter::Event)
        {
            return Err(lang
                .text(
                    "분류(triage) 동작은 이벤트 조건에서만 사용할 수 있습니다.",
                    "The triage action only works with an event condition.",
                )
                .to_string());
        }
        let msg_changed = before.as_ref().is_none_or(|b| {
            self.action_kind != b.action_kind || was_typed(&self.message, &b.message)
        });
        if msg_changed
            && self.action_kind == Some(ActionKind::MessagePm)
            && self.message.trim().is_empty()
        {
            return Err(lang
                .text(
                    "PM에게 보낼 메시지를 입력해 주세요.",
                    "Enter the message to send to the PM.",
                )
                .to_string());
        }
        let check_guards = match (&before, base) {
            (Some(b), Some(rec)) if self.guards_touched(b, extended_guards) => Some(&rec.guards),
            (None, None) if self.guards_touched_for_create(extended_guards) => None,
            _ => return Ok(()),
        };
        let empty = json!({});
        let _ = self.parse_guards_config(check_guards.unwrap_or(&empty), extended_guards, lang)?;
        Ok(())
    }

    fn edits(
        &self,
        base: &AutomationRecord,
        extended_guards: bool,
        lang: NaraDisplayLang,
    ) -> UpdateAutomationRequest {
        let before = Self::of(base);
        let trigger = if self.kind != before.kind {
            self.kind.map(|kind| match kind {
                TriggerKindFilter::Event => self.build_event_trigger(&json!({})),
                _ => new_trigger(kind, self.cron.trim(), &self.event),
            })
        } else if self.kind == Some(TriggerKindFilter::Cron) && was_typed(&self.cron, &before.cron)
        {
            Some(with_cron(&base.trigger, self.cron.trim()))
        } else if self.kind == Some(TriggerKindFilter::Event)
            && (self.event != before.event || self.event_filters_touched(&before))
        {
            Some(self.build_event_trigger(&base.trigger))
        } else {
            None
        };
        let action = if self.action_kind != before.action_kind {
            self.action_kind
                .map(|kind| self.build_action_from_kind(kind))
        } else {
            match self.action_kind {
                Some(kind) if kind.takes_prompt() && was_typed(&self.prompt, &before.prompt) => {
                    Some(with_prompt(&base.action, self.prompt.trim()))
                }
                Some(ActionKind::MessagePm) if was_typed(&self.message, &before.message) => {
                    Some(with_message(&base.action, self.message.trim()))
                }
                Some(ActionKind::Triage)
                    if was_typed(&self.instructions, &before.instructions)
                        || self.triage_comment != before.triage_comment
                        || self.triage_close_rejected != before.triage_close_rejected
                        || self.triage_auto_start != before.triage_auto_start =>
                {
                    Some(with_triage(
                        &base.action,
                        self.instructions.trim(),
                        &self.triage_policy(),
                    ))
                }
                _ => None,
            }
        };
        let guards = if self.guards_touched(&before, extended_guards) {
            self.parse_guards_config(&base.guards, extended_guards, lang)
                .ok()
                .map(|cfg| cfg.apply_to_value(&base.guards, extended_guards))
        } else {
            None
        };
        UpdateAutomationRequest {
            name: was_typed(&self.name, &before.name).then(|| self.name.trim().to_string()),
            description: was_typed(&self.description, &before.description)
                .then(|| self.description.trim().to_string()),
            enabled: (self.enabled != before.enabled).then_some(self.enabled),
            trigger,
            action,
            target: None,
            guards,
        }
    }

    fn creation(
        &self,
        target: Value,
        extended_guards: bool,
        lang: NaraDisplayLang,
    ) -> CreateAutomationRequest {
        let kind = self.kind.unwrap_or(TriggerKindFilter::Manual);
        let trigger = match kind {
            TriggerKindFilter::Event => self.build_event_trigger(&json!({})),
            _ => new_trigger(kind, self.cron.trim(), &self.event),
        };
        let action = self.build_action_from_kind(self.action_kind.unwrap_or(ActionKind::Prompt));
        let guards = if self.guards_touched_for_create(extended_guards) {
            self.parse_guards_config(&json!({}), extended_guards, lang)
                .map(|cfg| cfg.apply_to_value(&json!({}), extended_guards))
                .unwrap_or_else(|_| json!({}))
        } else {
            json!({})
        };
        CreateAutomationRequest {
            name: self.name.trim().to_string(),
            description: Some(self.description.trim().to_string()).filter(|d| !d.is_empty()),
            enabled: self.enabled,
            trigger,
            action,
            target,
            guards,
            work_key: None,
        }
    }

    fn rebase(
        &self,
        base: &AutomationRecord,
        latest: &AutomationRecord,
        extended_guards: bool,
        lang: NaraDisplayLang,
    ) -> (Self, Vec<&'static str>) {
        fn pick<T: Clone + PartialEq>(
            mine: &T,
            before: &T,
            now: &T,
            edited: bool,
            label: &'static str,
            clashes: &mut Vec<&'static str>,
        ) -> T {
            if !edited {
                return now.clone();
            }
            if now != before && now != mine {
                clashes.push(label);
            }
            mine.clone()
        }
        let before = Self::of(base);
        let now = Self::of(latest);
        let mut clashes = Vec::new();
        let mut next = Self {
            name: pick(
                &self.name,
                &before.name,
                &now.name,
                was_typed(&self.name, &before.name),
                lang.text("이름", "Name"),
                &mut clashes,
            ),
            description: pick(
                &self.description,
                &before.description,
                &now.description,
                was_typed(&self.description, &before.description),
                lang.text("설명", "Description"),
                &mut clashes,
            ),
            enabled: pick(
                &self.enabled,
                &before.enabled,
                &now.enabled,
                self.enabled != before.enabled,
                lang.text("켜짐", "Enabled"),
                &mut clashes,
            ),
            kind: self.kind,
            cron: self.cron.clone(),
            event: self.event.clone(),
            filter_labels: self.filter_labels.clone(),
            filter_authors: self.filter_authors.clone(),
            filter_branches: self.filter_branches.clone(),
            action_kind: self.action_kind,
            prompt: self.prompt.clone(),
            message: self.message.clone(),
            instructions: self.instructions.clone(),
            triage_comment: self.triage_comment,
            triage_close_rejected: self.triage_close_rejected,
            triage_auto_start: self.triage_auto_start,
            overlap_policy: self.overlap_policy.clone(),
            guard_max_concurrent: self.guard_max_concurrent.clone(),
            guard_max_per_day: self.guard_max_per_day.clone(),
            guard_quiet_enabled: self.guard_quiet_enabled,
            guard_quiet_start: self.guard_quiet_start.clone(),
            guard_quiet_end: self.guard_quiet_end.clone(),
            guard_catch_up_missed: self.guard_catch_up_missed,
        };
        let trigger_touched = self.kind != before.kind
            || (self.kind == Some(TriggerKindFilter::Cron) && was_typed(&self.cron, &before.cron))
            || (self.kind == Some(TriggerKindFilter::Event)
                && (self.event != before.event || self.event_filters_touched(&before)));
        if !trigger_touched {
            next.kind = now.kind;
            next.cron = now.cron;
            next.event = now.event;
            next.filter_labels = now.filter_labels;
            next.filter_authors = now.filter_authors;
            next.filter_branches = now.filter_branches;
        } else if self.kind == before.kind && now.kind == before.kind {
            if self.kind == Some(TriggerKindFilter::Cron) {
                next.cron = pick(
                    &self.cron,
                    &before.cron,
                    &now.cron,
                    was_typed(&self.cron, &before.cron),
                    lang.text("조건", "Condition"),
                    &mut clashes,
                );
            } else if self.kind == Some(TriggerKindFilter::Event) {
                let mut trig_clash = false;
                let mut pick_trig = |mine: &String, bef: &String, cur: &String, edited: bool| {
                    if !edited {
                        return cur.clone();
                    }
                    if cur != bef && cur != mine {
                        trig_clash = true;
                    }
                    mine.clone()
                };
                next.event = pick_trig(
                    &self.event,
                    &before.event,
                    &now.event,
                    self.event != before.event,
                );
                next.filter_labels = pick_trig(
                    &self.filter_labels,
                    &before.filter_labels,
                    &now.filter_labels,
                    was_typed(&self.filter_labels, &before.filter_labels),
                );
                next.filter_authors = pick_trig(
                    &self.filter_authors,
                    &before.filter_authors,
                    &now.filter_authors,
                    was_typed(&self.filter_authors, &before.filter_authors),
                );
                next.filter_branches = pick_trig(
                    &self.filter_branches,
                    &before.filter_branches,
                    &now.filter_branches,
                    was_typed(&self.filter_branches, &before.filter_branches),
                );
                if trig_clash {
                    clashes.push(lang.text("조건", "Condition"));
                }
            }
        } else if latest.trigger != base.trigger {
            clashes.push(lang.text("조건", "Condition"));
        }
        let action_kind_edited = self.action_kind != before.action_kind;
        let prompt_edited = before.action_kind.is_some_and(ActionKind::takes_prompt)
            && was_typed(&self.prompt, &before.prompt);
        let msg_edited = before.action_kind == Some(ActionKind::MessagePm)
            && was_typed(&self.message, &before.message);
        let instr_edited = before.action_kind == Some(ActionKind::Triage)
            && was_typed(&self.instructions, &before.instructions);
        let policy_edited = before.action_kind == Some(ActionKind::Triage)
            && (self.triage_comment != before.triage_comment
                || self.triage_close_rejected != before.triage_close_rejected
                || self.triage_auto_start != before.triage_auto_start);
        if action_kind_edited {
            if latest.action != base.action {
                clashes.push(lang.text("동작", "Action"));
            }
        } else if !prompt_edited && !msg_edited && !instr_edited && !policy_edited {
            next.action_kind = now.action_kind;
            next.prompt = now.prompt;
            next.message = now.message;
            next.instructions = now.instructions;
            next.triage_comment = now.triage_comment;
            next.triage_close_rejected = now.triage_close_rejected;
            next.triage_auto_start = now.triage_auto_start;
        } else if prompt_edited && !takes_prompt(&latest.action) {
            next.action_kind = now.action_kind;
            next.message = now.message;
            next.instructions = now.instructions;
            next.triage_comment = now.triage_comment;
            next.triage_close_rejected = now.triage_close_rejected;
            next.triage_auto_start = now.triage_auto_start;
            clashes.push(lang.text(ACTION_KIND, ACTION_KIND_EN));
        } else if (msg_edited && now.action_kind != Some(ActionKind::MessagePm))
            || ((instr_edited || policy_edited) && now.action_kind != Some(ActionKind::Triage))
        {
            next.action_kind = now.action_kind;
            next.prompt = now.prompt;
            if !msg_edited {
                next.message = now.message;
            }
            if !instr_edited {
                next.instructions = now.instructions;
            }
            if self.triage_comment == before.triage_comment {
                next.triage_comment = now.triage_comment;
            }
            if self.triage_close_rejected == before.triage_close_rejected {
                next.triage_close_rejected = now.triage_close_rejected;
            }
            if self.triage_auto_start == before.triage_auto_start {
                next.triage_auto_start = now.triage_auto_start;
            }
            clashes.push(lang.text(ACTION_KIND, ACTION_KIND_EN));
        } else {
            next.action_kind = now.action_kind;
            if prompt_edited {
                next.prompt = pick(
                    &self.prompt,
                    &before.prompt,
                    &now.prompt,
                    true,
                    lang.text("요청", "Request"),
                    &mut clashes,
                );
            } else {
                next.prompt = now.prompt;
            }
            if msg_edited {
                next.message = pick(
                    &self.message,
                    &before.message,
                    &now.message,
                    true,
                    lang.text("메시지", "Message"),
                    &mut clashes,
                );
            } else {
                next.message = now.message;
            }
            if instr_edited || policy_edited {
                let mut triage_clash = false;
                if !instr_edited {
                    next.instructions = now.instructions;
                } else if now.instructions != before.instructions
                    && now.instructions != self.instructions
                {
                    triage_clash = true;
                }
                if self.triage_comment == before.triage_comment {
                    next.triage_comment = now.triage_comment;
                } else if now.triage_comment != before.triage_comment
                    && now.triage_comment != self.triage_comment
                {
                    triage_clash = true;
                }
                if self.triage_close_rejected == before.triage_close_rejected {
                    next.triage_close_rejected = now.triage_close_rejected;
                } else if now.triage_close_rejected != before.triage_close_rejected
                    && now.triage_close_rejected != self.triage_close_rejected
                {
                    triage_clash = true;
                }
                if self.triage_auto_start == before.triage_auto_start {
                    next.triage_auto_start = now.triage_auto_start;
                } else if now.triage_auto_start != before.triage_auto_start
                    && now.triage_auto_start != self.triage_auto_start
                {
                    triage_clash = true;
                }
                if triage_clash {
                    clashes.push(lang.text("동작", "Action"));
                }
            } else {
                next.instructions = now.instructions;
                next.triage_comment = now.triage_comment;
                next.triage_close_rejected = now.triage_close_rejected;
                next.triage_auto_start = now.triage_auto_start;
            }
        }
        if !self.guards_touched(&before, extended_guards) {
            next.overlap_policy = now.overlap_policy;
            next.guard_max_concurrent = now.guard_max_concurrent;
            next.guard_max_per_day = now.guard_max_per_day;
            next.guard_quiet_enabled = now.guard_quiet_enabled;
            next.guard_quiet_start = now.guard_quiet_start;
            next.guard_quiet_end = now.guard_quiet_end;
            next.guard_catch_up_missed = now.guard_catch_up_missed;
        } else {
            let mut guard_clash = false;
            if self.overlap_policy == before.overlap_policy {
                next.overlap_policy = now.overlap_policy;
            } else if now.overlap_policy != before.overlap_policy
                && now.overlap_policy != self.overlap_policy
            {
                guard_clash = true;
            }
            if extended_guards {
                let quiet_toggle_edited = self.guard_quiet_enabled != before.guard_quiet_enabled;
                if !quiet_toggle_edited {
                    next.guard_quiet_enabled = now.guard_quiet_enabled;
                } else if now.guard_quiet_enabled != before.guard_quiet_enabled
                    && now.guard_quiet_enabled != self.guard_quiet_enabled
                {
                    guard_clash = true;
                }
                if self.guard_catch_up_missed == before.guard_catch_up_missed {
                    next.guard_catch_up_missed = now.guard_catch_up_missed;
                } else if now.guard_catch_up_missed != before.guard_catch_up_missed
                    && now.guard_catch_up_missed != self.guard_catch_up_missed
                {
                    guard_clash = true;
                }
                let mut check = |mine: &String, bef: &String, cur: &String, edited: bool| {
                    if !edited {
                        return cur.clone();
                    }
                    if cur != bef && cur != mine {
                        guard_clash = true;
                    }
                    mine.clone()
                };
                next.guard_max_concurrent = check(
                    &self.guard_max_concurrent,
                    &before.guard_max_concurrent,
                    &now.guard_max_concurrent,
                    was_typed(&self.guard_max_concurrent, &before.guard_max_concurrent),
                );
                next.guard_max_per_day = check(
                    &self.guard_max_per_day,
                    &before.guard_max_per_day,
                    &now.guard_max_per_day,
                    was_typed(&self.guard_max_per_day, &before.guard_max_per_day),
                );
                if next.guard_quiet_enabled {
                    let quiet_start_edited = self.guard_quiet_enabled
                        && was_typed(&self.guard_quiet_start, &before.guard_quiet_start);
                    let quiet_end_edited = self.guard_quiet_enabled
                        && was_typed(&self.guard_quiet_end, &before.guard_quiet_end);
                    next.guard_quiet_start = check(
                        &self.guard_quiet_start,
                        &before.guard_quiet_start,
                        &now.guard_quiet_start,
                        quiet_start_edited,
                    );
                    next.guard_quiet_end = check(
                        &self.guard_quiet_end,
                        &before.guard_quiet_end,
                        &now.guard_quiet_end,
                        quiet_end_edited,
                    );
                } else {
                    next.guard_quiet_start = now.guard_quiet_start;
                    next.guard_quiet_end = now.guard_quiet_end;
                }
            } else {
                next.guard_max_concurrent = now.guard_max_concurrent;
                next.guard_max_per_day = now.guard_max_per_day;
                next.guard_quiet_enabled = now.guard_quiet_enabled;
                next.guard_quiet_start = now.guard_quiet_start;
                next.guard_quiet_end = now.guard_quiet_end;
                next.guard_catch_up_missed = now.guard_catch_up_missed;
            }
            if guard_clash {
                clashes.push(lang.text("보호 설정", "Safeguards"));
            }
        }
        (next, clashes)
    }
}

fn with_edits(base: &AutomationRecord, edits: UpdateAutomationRequest) -> AutomationRecord {
    let mut next = base.clone();
    next.name = edits.name.unwrap_or(next.name);
    next.description = edits.description.or(next.description);
    next.enabled = edits.enabled.unwrap_or(next.enabled);
    next.trigger = edits.trigger.unwrap_or(next.trigger);
    next.action = edits.action.unwrap_or(next.action);
    next.guards = edits.guards.unwrap_or(next.guards);
    next
}

fn post_rebase_invalid_triage(
    merged: &AutomationDraft,
    latest: &AutomationRecord,
    lang: NaraDisplayLang,
) -> Option<&'static str> {
    let now = AutomationDraft::of(latest);
    if merged.action_kind == Some(ActionKind::Triage)
        && merged.kind != Some(TriggerKindFilter::Event)
        && (merged.action_kind != now.action_kind || merged.kind != now.kind)
    {
        return Some(lang.text(
            "분류(triage) 동작은 이벤트 조건에서만 사용할 수 있습니다.",
            "The triage action only works with an event condition.",
        ));
    }
    None
}

enum EditOutcome {
    Saved(Box<AutomationRecord>),
    Unchanged,
    Clash {
        latest: Box<AutomationRecord>,
        labels: Vec<&'static str>,
    },
    Invalid {
        latest: Box<AutomationRecord>,
        message: &'static str,
    },
}

async fn send_edits(
    client: &DeskClient,
    base: &AutomationRecord,
    draft: &AutomationDraft,
    extended_guards: bool,
    lang: NaraDisplayLang,
) -> Result<EditOutcome, desk_protocol::DeskError> {
    let nothing = UpdateAutomationRequest::default();
    if draft.edits(base, extended_guards, lang) == nothing {
        return Ok(EditOutcome::Unchanged);
    }
    let latest = client.get_automation(&base.id).await?;
    let (merged, labels) = draft.rebase(base, &latest, extended_guards, lang);
    if !labels.is_empty() {
        return Ok(EditOutcome::Clash {
            latest: Box::new(latest),
            labels,
        });
    }
    if let Some(message) = post_rebase_invalid_triage(&merged, &latest, lang) {
        return Ok(EditOutcome::Invalid {
            latest: Box::new(latest),
            message,
        });
    }
    let edits = merged.edits(&latest, extended_guards, lang);
    let saved = if edits == nothing {
        latest
    } else {
        client.update_automation(&base.id, &edits).await?
    };
    Ok(EditOutcome::Saved(Box::new(saved)))
}

fn clash_message(labels: &[&str], lang: NaraDisplayLang) -> String {
    let values: Vec<&str> = labels
        .iter()
        .copied()
        .filter(|label| *label != lang.text(ACTION_KIND, ACTION_KIND_EN))
        .collect();
    let mut parts = Vec::new();
    if !values.is_empty() {
        parts.push(lang_format!(lang,
            "편집하는 동안 다른 곳에서 {} 값을 바꿨습니다. 아직 저장하지 않았습니다. 내용을 확인하고 다시 저장하면 이 화면의 값으로 바뀝니다.", "{} changed elsewhere while you were editing. Nothing is saved yet. Check the values and save again to use the ones on this screen.",
            values.join(", ")
        ));
    }
    if values.len() != labels.len() {
        parts.push(
            lang.text("다른 곳에서 동작 종류를 바꿔서 여기서 쓴 요청은 저장할 수 없습니다. 아직 저장하지 않았습니다. 다시 저장하면 요청을 뺀 나머지만 저장됩니다.", "The action type changed elsewhere, so the request written here can't be saved. Nothing is saved yet. Save again to save everything except the request.")
                .to_string(),
        );
    }
    parts.join(" ")
}

/// Maps an automation run status to a Korean label and semantic [`StatusTone`].
pub fn run_status_badge(status: &str, lang: NaraDisplayLang) -> (&'static str, StatusTone) {
    match status.trim().to_ascii_lowercase().as_str() {
        "running" => (lang.text("실행 중", "Running"), StatusTone::Running),
        "queued" => (lang.text("대기 중", "Queued"), StatusTone::Needs),
        "succeeded" | "completed" | "done" => (lang.text("완료", "Done"), StatusTone::Done),
        "skipped" => (lang.text("건너뜀", "Skipped"), StatusTone::Refusal),
        "cancelled" => (lang.text("취소됨", "Canceled"), StatusTone::Idle),
        "failed" | "error" => (lang.text("실패", "Failed"), StatusTone::Failed),
        _ => (lang.text("대기", "Waiting"), StatusTone::Idle),
    }
}

/// Callbacks connecting [`AutomationsPane`] back to host navigation.
#[derive(Clone)]
pub struct AutomationsPaneCallbacks {
    pub on_open_schedule: Arc<dyn Fn() + Send + Sync>,
    pub on_open_session: Arc<dyn Fn(String) + Send + Sync>,
}

fn same_client(a: Option<&DeskClient>, b: Option<&DeskClient>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.config().base_url() == b.config().base_url()
                && a.config().token() == b.config().token()
        }
        _ => false,
    }
}

/// Native GPUI Automations management pane with CRUD, run history, JSON export/import, and project settings.
pub struct AutomationsPane {
    pub focus_handle: FocusHandle,
    pub display_lang: NaraDisplayLang,
    theme_mode: ThemeMode,
    runtime: Arc<Runtime>,
    client: Option<DeskClient>,
    active_project_id: Option<String>,
    active_project_name: Option<String>,
    pub(crate) active_tab: AutomationsTab,
    trigger_filter: TriggerKindFilter,
    run_filter: RunStatusFilter,
    pub(crate) automations: Vec<AutomationRecord>,
    runs: Vec<AutomationRunRecord>,
    upcoming: Vec<Value>,
    upcoming_error: Option<String>,
    capabilities: Option<Capabilities>,
    project_settings: Option<ProjectAutomationSettings>,
    exported: Option<SavedAutomations>,
    export_folder: Option<PathBuf>,
    context_gate: Arc<Mutex<u64>>,
    pub(crate) loading: bool,
    pub(crate) busy: bool,
    transfer_busy: bool,
    pub(crate) edit_loading: bool,
    pub(crate) saving: bool,
    request_gen: u64,
    edit_request_gen: u64,
    pub(crate) error_message: Option<String>,
    load_error: Option<String>,
    pub(crate) status_message: Option<String>,
    pub(crate) editor_open: bool,
    pub(crate) editor_notice: Option<String>,
    pub(crate) closed_failures: Vec<String>,
    editing: Option<AutomationRecord>,
    draft_enabled: bool,
    draft_trigger_type: Option<TriggerKindFilter>,
    draft_event: String,
    draft_action_kind: Option<ActionKind>,
    draft_triage_comment: bool,
    draft_triage_close_rejected: bool,
    draft_triage_auto_start: bool,
    draft_overlap_policy: String,
    draft_guard_quiet_enabled: bool,
    draft_guard_catch_up_missed: bool,
    name_composer: ComposerBuffer,
    desc_composer: ComposerBuffer,
    cron_composer: ComposerBuffer,
    prompt_composer: ComposerBuffer,
    message_composer: ComposerBuffer,
    instructions_composer: ComposerBuffer,
    filter_labels_composer: ComposerBuffer,
    filter_authors_composer: ComposerBuffer,
    filter_branches_composer: ComposerBuffer,
    guard_max_concurrent_composer: ComposerBuffer,
    guard_max_per_day_composer: ComposerBuffer,
    guard_quiet_start_composer: ComposerBuffer,
    guard_quiet_end_composer: ComposerBuffer,
    import_composer: ComposerBuffer,
    active_field: Option<AutoField>,
    cursor_blink: CursorBlink,
    field_bounds: [Option<Bounds<Pixels>>; AUTO_FIELD_COUNT],
    field_caret_x: [Option<Pixels>; AUTO_FIELD_COUNT],
    main_scroll: ScrollHandle,
    callbacks: AutomationsPaneCallbacks,
    pub(crate) layout_probe: Option<ChildLayoutProbe>,
}

impl AutomationsPane {
    /// Creates a new [`AutomationsPane`] bound to the shared Tokio runtime.
    pub fn new(
        cx: &mut Context<Self>,
        runtime: Arc<Runtime>,
        callbacks: AutomationsPaneCallbacks,
    ) -> Self {
        let mut cron_composer = ComposerBuffer::new();
        cron_composer.replace_text_in_range(None, DEFAULT_CRON);
        let mut guard_quiet_start_composer = ComposerBuffer::new();
        guard_quiet_start_composer.replace_text_in_range(None, DEFAULT_QUIET_START);
        let mut guard_quiet_end_composer = ComposerBuffer::new();
        guard_quiet_end_composer.replace_text_in_range(None, DEFAULT_QUIET_END);
        Self {
            focus_handle: cx.focus_handle(),
            display_lang: NaraDisplayLang::Ko,
            theme_mode: ThemeMode::Dark,
            runtime,
            client: None,
            active_project_id: None,
            active_project_name: None,
            active_tab: AutomationsTab::List,
            trigger_filter: TriggerKindFilter::All,
            run_filter: RunStatusFilter::All,
            automations: Vec::new(),
            runs: Vec::new(),
            upcoming: Vec::new(),
            upcoming_error: None,
            capabilities: None,
            project_settings: None,
            exported: None,
            export_folder: None,
            context_gate: Arc::new(Mutex::new(0)),
            loading: false,
            busy: false,
            transfer_busy: false,
            edit_loading: false,
            saving: false,
            request_gen: 0,
            edit_request_gen: 0,
            error_message: None,
            load_error: None,
            status_message: None,
            editor_open: false,
            editor_notice: None,
            closed_failures: Vec::new(),
            editing: None,
            draft_enabled: true,
            draft_trigger_type: Some(TriggerKindFilter::Manual),
            draft_event: DEFAULT_AUTOMATION_EVENT.to_string(),
            draft_action_kind: Some(ActionKind::Prompt),
            draft_triage_comment: true,
            draft_triage_close_rejected: false,
            draft_triage_auto_start: false,
            draft_overlap_policy: "skip-if-running".to_string(),
            draft_guard_quiet_enabled: false,
            draft_guard_catch_up_missed: false,
            name_composer: ComposerBuffer::new(),
            desc_composer: ComposerBuffer::new(),
            cron_composer,
            prompt_composer: ComposerBuffer::new(),
            message_composer: ComposerBuffer::new(),
            instructions_composer: ComposerBuffer::new(),
            filter_labels_composer: ComposerBuffer::new(),
            filter_authors_composer: ComposerBuffer::new(),
            filter_branches_composer: ComposerBuffer::new(),
            guard_max_concurrent_composer: ComposerBuffer::new(),
            guard_max_per_day_composer: ComposerBuffer::new(),
            guard_quiet_start_composer,
            guard_quiet_end_composer,
            import_composer: ComposerBuffer::new(),
            active_field: None,
            cursor_blink: CursorBlink::default(),
            field_bounds: [None; AUTO_FIELD_COUNT],
            field_caret_x: [None; AUTO_FIELD_COUNT],
            main_scroll: ScrollHandle::new(),
            callbacks,
            layout_probe: None,
        }
    }

    fn probe_children(&self, tag: &'static str, el: gpui::Div) -> gpui::Div {
        probe_div_children(self.layout_probe.as_ref(), tag, el)
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_capabilities(&mut self, caps: Option<Capabilities>, cx: &mut Context<Self>) {
        let was_allowed = upcoming_allowed(self.capabilities.as_ref());
        let next_allowed = upcoming_allowed(caps.as_ref());
        let was_ext_guards = extended_guards_allowed(self.capabilities.as_ref());
        let next_ext_guards = extended_guards_allowed(caps.as_ref());
        self.capabilities = caps;
        if !next_allowed {
            self.upcoming.clear();
            self.upcoming_error = None;
        }
        if was_allowed != next_allowed {
            if next_allowed && self.client.is_some() {
                self.reload(cx);
            } else {
                cx.notify();
            }
        } else if was_ext_guards != next_ext_guards {
            cx.notify();
        }
    }

    fn current_context_gen(&self) -> u64 {
        *self
            .context_gate
            .lock()
            .unwrap_or_else(|err| err.into_inner())
    }

    fn invalidate_context(&mut self) {
        let mut guard = self
            .context_gate
            .lock()
            .unwrap_or_else(|err| err.into_inner());
        *guard = guard.wrapping_add(1);
        drop(guard);
        self.exported = None;
        self.status_message = None;
        self.busy = false;
        self.transfer_busy = false;
    }

    pub fn set_context(
        &mut self,
        client: Option<DeskClient>,
        project_id: Option<String>,
        project_name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let connection_changed = !same_client(self.client.as_ref(), client.as_ref());
        let project_changed = self.active_project_id != project_id;
        let name_changed = self.active_project_name != project_name;
        if connection_changed || project_changed {
            self.invalidate_context();
        }
        if client.is_none() && connection_changed {
            self.request_gen = self.request_gen.wrapping_add(1);
            self.loading = false;
        }
        self.client = client;
        self.active_project_id = project_id;
        self.active_project_name = project_name;
        if self.client.is_some() {
            self.reload(cx);
        } else if connection_changed || project_changed || name_changed {
            cx.notify();
        }
    }

    /// Seeds local fixture records for deterministic testing and layout measurement.
    #[allow(dead_code)]
    pub fn seed_fixtures(
        &mut self,
        automations: Vec<AutomationRecord>,
        runs: Vec<AutomationRunRecord>,
        project_settings: Option<ProjectAutomationSettings>,
    ) {
        self.automations = automations;
        self.runs = runs;
        self.project_settings = project_settings;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn automation_ids(&self) -> Vec<String> {
        self.automations.iter().map(|a| a.id.clone()).collect()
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
        self.active_project_id = project_id;
        self.active_project_name = project_name;
        if self.active_project_id.is_none() {
            self.project_settings = None;
        }
        if project_changed {
            self.invalidate_context();
            if self.client.is_some() {
                self.reload(cx);
            } else {
                cx.notify();
            }
        } else {
            cx.notify();
        }
    }

    pub(crate) fn press_refresh(&mut self, cx: &mut Context<Self>) {
        self.closed_failures.clear();
        cx.notify();
        self.reload(cx);
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        if self.client.is_some() {
            self.error_message = None;
        }
        self.refresh(cx);
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let project_id = self.active_project_id.clone();
        let fetch_upcoming = upcoming_allowed(self.capabilities.as_ref());
        self.request_gen = self.request_gen.wrapping_add(1);
        let req_gen = self.request_gen;
        self.loading = true;
        if !fetch_upcoming {
            self.upcoming.clear();
            self.upcoming_error = None;
        }
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let (autos, runs, upcoming, settings) = tokio::join!(
                client.list_all_automations(None),
                client.list_automation_runs(100),
                async {
                    if fetch_upcoming {
                        Some(client.list_upcoming_automations().await)
                    } else {
                        None
                    }
                },
                async {
                    match project_id.as_deref() {
                        Some(pid) => Some(client.get_project_automation_settings(pid).await),
                        None => None,
                    }
                },
            );
            let _ = tx.send((autos, runs, upcoming, settings)).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok((autos, runs, upcoming, settings)) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.request_gen != req_gen {
                        return;
                    }
                    pane.loading = false;
                    match autos {
                        Ok(list) => {
                            if pane.load_error.is_some() && pane.load_error == pane.error_message {
                                pane.error_message = None;
                            }
                            pane.load_error = None;
                            if let Some(ref editing) = pane.editing
                                && !list.iter().any(|item| item.id == editing.id)
                            {
                                pane.close_editor();
                                pane.error_message = Some(
                                    pane.display_lang
                                        .text(DELETED_NOTICE, DELETED_NOTICE_EN)
                                        .to_string(),
                                );
                            }
                            pane.automations = list;
                        }
                        Err(err) if pane.error_message.is_none() => {
                            pane.load_error = Some(err.to_string());
                            pane.error_message = pane.load_error.clone();
                        }
                        Err(_) => {}
                    }
                    if let Ok(run_list) = runs {
                        pane.runs = run_list;
                    }
                    if upcoming_allowed(pane.capabilities.as_ref()) {
                        match upcoming {
                            Some(Ok(Value::Array(items))) => {
                                pane.upcoming = items;
                                pane.upcoming_error = None;
                            }
                            Some(Ok(_)) => {
                                pane.upcoming.clear();
                                pane.upcoming_error = Some(
                                    pane.display_lang
                                        .text(
                                            "예정 실행 응답 형식이 올바르지 않습니다.",
                                            "The upcoming runs response has an unexpected format.",
                                        )
                                        .to_string(),
                                );
                            }
                            Some(Err(err)) => {
                                pane.upcoming.clear();
                                pane.upcoming_error = Some(err.to_string());
                            }
                            None => {}
                        }
                    } else {
                        pane.upcoming.clear();
                        pane.upcoming_error = None;
                    }
                    match settings {
                        Some(Ok(ps)) => pane.project_settings = Some(ps),
                        None => pane.project_settings = None,
                        _ => {}
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn field_index(field: AutoField) -> usize {
        match field {
            AutoField::Name => 0,
            AutoField::Description => 1,
            AutoField::Cron => 2,
            AutoField::Prompt => 3,
            AutoField::Message => 4,
            AutoField::Instructions => 5,
            AutoField::FilterLabels => 6,
            AutoField::FilterAuthors => 7,
            AutoField::FilterBranches => 8,
            AutoField::GuardMaxConcurrent => 9,
            AutoField::GuardMaxPerDay => 10,
            AutoField::GuardQuietStart => 11,
            AutoField::GuardQuietEnd => 12,
            AutoField::ImportJson => 13,
        }
    }

    pub(crate) fn composer_for(&self, field: AutoField) -> &ComposerBuffer {
        match field {
            AutoField::Name => &self.name_composer,
            AutoField::Description => &self.desc_composer,
            AutoField::Cron => &self.cron_composer,
            AutoField::Prompt => &self.prompt_composer,
            AutoField::Message => &self.message_composer,
            AutoField::Instructions => &self.instructions_composer,
            AutoField::FilterLabels => &self.filter_labels_composer,
            AutoField::FilterAuthors => &self.filter_authors_composer,
            AutoField::FilterBranches => &self.filter_branches_composer,
            AutoField::GuardMaxConcurrent => &self.guard_max_concurrent_composer,
            AutoField::GuardMaxPerDay => &self.guard_max_per_day_composer,
            AutoField::GuardQuietStart => &self.guard_quiet_start_composer,
            AutoField::GuardQuietEnd => &self.guard_quiet_end_composer,
            AutoField::ImportJson => &self.import_composer,
        }
    }

    fn composer_for_mut(&mut self, field: AutoField) -> &mut ComposerBuffer {
        match field {
            AutoField::Name => &mut self.name_composer,
            AutoField::Description => &mut self.desc_composer,
            AutoField::Cron => &mut self.cron_composer,
            AutoField::Prompt => &mut self.prompt_composer,
            AutoField::Message => &mut self.message_composer,
            AutoField::Instructions => &mut self.instructions_composer,
            AutoField::FilterLabels => &mut self.filter_labels_composer,
            AutoField::FilterAuthors => &mut self.filter_authors_composer,
            AutoField::FilterBranches => &mut self.filter_branches_composer,
            AutoField::GuardMaxConcurrent => &mut self.guard_max_concurrent_composer,
            AutoField::GuardMaxPerDay => &mut self.guard_max_per_day_composer,
            AutoField::GuardQuietStart => &mut self.guard_quiet_start_composer,
            AutoField::GuardQuietEnd => &mut self.guard_quiet_end_composer,
            AutoField::ImportJson => &mut self.import_composer,
        }
    }

    fn shows_prompt(&self) -> bool {
        self.draft_action_kind.is_some_and(ActionKind::takes_prompt)
            || !self.prompt_composer.text().is_empty()
    }

    fn typing_field(&self) -> Option<AutoField> {
        let field = self.active_field?;
        let allowed = match field {
            AutoField::Prompt => self.shows_prompt(),
            AutoField::Message => self.draft_action_kind == Some(ActionKind::MessagePm),
            AutoField::Instructions => self.draft_action_kind == Some(ActionKind::Triage),
            AutoField::Cron => self.draft_trigger_type == Some(TriggerKindFilter::Cron),
            AutoField::FilterLabels => {
                self.draft_trigger_type == Some(TriggerKindFilter::Event)
                    && event_filter_fields(&self.draft_event).contains(&"labels")
            }
            AutoField::FilterAuthors => {
                self.draft_trigger_type == Some(TriggerKindFilter::Event)
                    && event_filter_fields(&self.draft_event).contains(&"authors")
            }
            AutoField::FilterBranches => {
                self.draft_trigger_type == Some(TriggerKindFilter::Event)
                    && event_filter_fields(&self.draft_event).contains(&"branches")
            }
            AutoField::GuardMaxConcurrent | AutoField::GuardMaxPerDay => {
                extended_guards_allowed(self.capabilities.as_ref())
            }
            AutoField::GuardQuietStart | AutoField::GuardQuietEnd => {
                extended_guards_allowed(self.capabilities.as_ref())
                    && self.draft_guard_quiet_enabled
            }
            AutoField::Name | AutoField::Description | AutoField::ImportJson => true,
        };
        allowed.then_some(field)
    }

    pub(crate) fn focus_field(
        &mut self,
        field: AutoField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_field = Some(field);
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub(crate) fn open_create_editor(&mut self, cx: &mut Context<Self>) {
        self.close_editor();
        self.editor_open = true;
        self.draft_enabled = true;
        self.draft_trigger_type = Some(TriggerKindFilter::Manual);
        self.draft_event = DEFAULT_AUTOMATION_EVENT.to_string();
        self.draft_action_kind = Some(ActionKind::Prompt);
        self.draft_triage_comment = true;
        self.draft_triage_close_rejected = false;
        self.draft_triage_auto_start = false;
        self.draft_overlap_policy = "skip-if-running".to_string();
        self.draft_guard_quiet_enabled = false;
        self.draft_guard_catch_up_missed = false;
        set_composer(&mut self.name_composer, "");
        set_composer(&mut self.desc_composer, "");
        set_composer(&mut self.cron_composer, DEFAULT_CRON);
        set_composer(&mut self.prompt_composer, "");
        set_composer(&mut self.message_composer, "");
        set_composer(&mut self.instructions_composer, "");
        set_composer(&mut self.filter_labels_composer, "");
        set_composer(&mut self.filter_authors_composer, "");
        set_composer(&mut self.filter_branches_composer, "");
        set_composer(&mut self.guard_max_concurrent_composer, "");
        set_composer(&mut self.guard_max_per_day_composer, "");
        set_composer(&mut self.guard_quiet_start_composer, DEFAULT_QUIET_START);
        set_composer(&mut self.guard_quiet_end_composer, DEFAULT_QUIET_END);
        self.error_message = None;
        cx.notify();
    }

    pub(crate) fn pick_trigger(&mut self, kind: TriggerKindFilter, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving {
            return;
        }
        self.draft_trigger_type = Some(kind);
        cx.notify();
    }

    pub(crate) fn pick_event(&mut self, event: &str, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving {
            return;
        }
        self.draft_event = canonical_automation_event_name(event).to_string();
        cx.notify();
    }

    pub(crate) fn pick_action(&mut self, kind: ActionKind, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving || self.draft_action_kind == Some(kind) {
            return;
        }
        let carried = match self.draft_action_kind {
            Some(ActionKind::Prompt | ActionKind::StartSession) => {
                self.prompt_composer.text().to_string()
            }
            Some(ActionKind::MessagePm) => self.message_composer.text().to_string(),
            Some(ActionKind::Triage) => self.instructions_composer.text().to_string(),
            None => String::new(),
        };
        set_composer(&mut self.prompt_composer, "");
        set_composer(&mut self.message_composer, "");
        set_composer(&mut self.instructions_composer, "");
        match kind {
            ActionKind::Prompt | ActionKind::StartSession => {
                set_composer(&mut self.prompt_composer, &carried);
            }
            ActionKind::MessagePm => {
                set_composer(&mut self.message_composer, &carried);
            }
            ActionKind::Triage => {
                set_composer(&mut self.instructions_composer, &carried);
            }
        }
        let reset_policy = self
            .editing
            .as_ref()
            .map(|auto| AutomationTriagePolicy::from_action_value(&auto.action))
            .unwrap_or_default();
        self.draft_triage_comment = reset_policy.comment;
        self.draft_triage_close_rejected = reset_policy.close_rejected;
        self.draft_triage_auto_start = reset_policy.auto_start;
        self.draft_action_kind = Some(kind);
        cx.notify();
    }

    pub(crate) fn pick_overlap_policy(&mut self, policy: &str, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving || !AUTOMATION_OVERLAP_POLICIES.contains(&policy) {
            return;
        }
        self.draft_overlap_policy = policy.to_string();
        cx.notify();
    }

    pub(crate) fn flip_triage_flag(&mut self, flag: &str, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving {
            return;
        }
        match flag {
            "comment" => self.draft_triage_comment = !self.draft_triage_comment,
            "closeRejected" => self.draft_triage_close_rejected = !self.draft_triage_close_rejected,
            "autoStart" => self.draft_triage_auto_start = !self.draft_triage_auto_start,
            _ => return,
        }
        cx.notify();
    }

    pub(crate) fn flip_quiet_hours(&mut self, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving {
            return;
        }
        self.draft_guard_quiet_enabled = !self.draft_guard_quiet_enabled;
        cx.notify();
    }

    pub(crate) fn flip_catch_up(&mut self, cx: &mut Context<Self>) {
        if self.edit_loading || self.saving {
            return;
        }
        self.draft_guard_catch_up_missed = !self.draft_guard_catch_up_missed;
        cx.notify();
    }

    pub(crate) fn flip_enabled(&mut self, cx: &mut Context<Self>) {
        self.draft_enabled = !self.draft_enabled;
        cx.notify();
    }

    fn draft(&self) -> AutomationDraft {
        AutomationDraft {
            name: self.name_composer.text().to_string(),
            description: self.desc_composer.text().to_string(),
            enabled: self.draft_enabled,
            kind: self.draft_trigger_type,
            cron: self.cron_composer.text().to_string(),
            event: self.draft_event.clone(),
            filter_labels: self.filter_labels_composer.text().to_string(),
            filter_authors: self.filter_authors_composer.text().to_string(),
            filter_branches: self.filter_branches_composer.text().to_string(),
            action_kind: self.draft_action_kind,
            prompt: self.prompt_composer.text().to_string(),
            message: self.message_composer.text().to_string(),
            instructions: self.instructions_composer.text().to_string(),
            triage_comment: self.draft_triage_comment,
            triage_close_rejected: self.draft_triage_close_rejected,
            triage_auto_start: self.draft_triage_auto_start,
            overlap_policy: self.draft_overlap_policy.clone(),
            guard_max_concurrent: self.guard_max_concurrent_composer.text().to_string(),
            guard_max_per_day: self.guard_max_per_day_composer.text().to_string(),
            guard_quiet_enabled: self.draft_guard_quiet_enabled,
            guard_quiet_start: self.guard_quiet_start_composer.text().to_string(),
            guard_quiet_end: self.guard_quiet_end_composer.text().to_string(),
            guard_catch_up_missed: self.draft_guard_catch_up_missed,
        }
    }

    fn show_draft(&mut self, next: AutomationDraft) {
        self.draft_enabled = next.enabled;
        self.draft_trigger_type = next.kind;
        self.draft_event = next.event;
        self.draft_action_kind = next.action_kind;
        self.draft_triage_comment = next.triage_comment;
        self.draft_triage_close_rejected = next.triage_close_rejected;
        self.draft_triage_auto_start = next.triage_auto_start;
        self.draft_overlap_policy = next.overlap_policy;
        self.draft_guard_quiet_enabled = next.guard_quiet_enabled;
        self.draft_guard_catch_up_missed = next.guard_catch_up_missed;
        for (buf, text) in [
            (&mut self.name_composer, next.name),
            (&mut self.desc_composer, next.description),
            (&mut self.cron_composer, next.cron),
            (&mut self.prompt_composer, next.prompt),
            (&mut self.message_composer, next.message),
            (&mut self.instructions_composer, next.instructions),
            (&mut self.filter_labels_composer, next.filter_labels),
            (&mut self.filter_authors_composer, next.filter_authors),
            (&mut self.filter_branches_composer, next.filter_branches),
            (
                &mut self.guard_max_concurrent_composer,
                next.guard_max_concurrent,
            ),
            (&mut self.guard_max_per_day_composer, next.guard_max_per_day),
            (&mut self.guard_quiet_start_composer, next.guard_quiet_start),
            (&mut self.guard_quiet_end_composer, next.guard_quiet_end),
        ] {
            if buf.text() != text {
                set_composer(buf, &text);
            }
        }
    }

    fn adopt_latest(
        &mut self,
        base: &AutomationRecord,
        latest: AutomationRecord,
    ) -> Vec<&'static str> {
        let lang = self.display_lang;
        let ext_guards = extended_guards_allowed(self.capabilities.as_ref());
        let (next, labels) = self.draft().rebase(base, &latest, ext_guards, lang);
        self.show_draft(next);
        self.editing = Some(latest);
        labels
    }

    pub(crate) fn open_edit_editor(&mut self, auto: &AutomationRecord, cx: &mut Context<Self>) {
        let target_id = auto.id.clone();
        self.close_editor();
        self.editor_open = true;
        self.show_draft(AutomationDraft::of(auto));
        self.editing = Some(auto.clone());
        self.error_message = None;
        let edit_gen = self.edit_request_gen;
        if let Some(client) = self.client.clone() {
            self.edit_loading = true;
            let (tx, rx) = async_channel::bounded(1);
            self.runtime.spawn(async move {
                let res = client
                    .get_automation(&target_id)
                    .await
                    .map_err(|err| (is_not_found_error(&err), err.to_string()));
                let _ = tx.send(res).await;
            });
            let base = auto.clone();
            cx.spawn(async move |this, cx| {
                if let Ok(res) = rx.recv().await {
                    let _ = this.update(cx, |pane, cx| {
                        if pane.edit_request_gen != edit_gen {
                            return;
                        }
                        pane.edit_loading = false;
                        match res {
                            Ok(fresh) => {
                                let labels = pane.adopt_latest(&base, fresh);
                                if !labels.is_empty() {
                                    pane.editor_notice =
                                        Some(clash_message(&labels, pane.display_lang));
                                }
                            }
                            Err((true, _)) => {
                                pane.leave_deleted(cx);
                            }
                            Err((false, err)) => {
                                pane.editor_notice = Some(err);
                            }
                        }
                        cx.notify();
                    });
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn leave_deleted(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        self.close_editor();
        self.error_message = Some(lang.text(DELETED_NOTICE, DELETED_NOTICE_EN).to_string());
        self.refresh(cx);
    }

    pub(crate) fn close_editor(&mut self) {
        self.edit_request_gen = self.edit_request_gen.wrapping_add(1);
        self.edit_loading = false;
        self.saving = false;
        self.editor_open = false;
        self.editor_notice = None;
        self.editing = None;
    }

    pub(crate) fn save_editor(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.saving {
            return;
        }
        if self.edit_loading {
            self.status_message = Some(
                lang.text(
                    "최신 자동화 정의를 불러오는 중입니다.",
                    "Loading the latest automation definition.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        }
        let Some(client) = self.client.clone() else {
            self.editor_notice = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        let draft = self.draft();
        let base = self.editing.clone();
        let ext_guards = extended_guards_allowed(self.capabilities.as_ref());
        if let Err(msg) = draft.validate_for_save(base.as_ref(), ext_guards, lang) {
            self.editor_notice = Some(msg);
            cx.notify();
            return;
        }
        let target = match self.active_project_id.as_deref() {
            Some(pid) => json!({ "projectId": pid }),
            None => json!({}),
        };

        self.saving = true;
        self.editor_notice = None;
        self.error_message = None;
        let edit_gen = self.edit_request_gen;
        let (tx, rx) = async_channel::bounded(1);
        let (sent, sent_base) = (draft.clone(), base.clone());
        self.runtime.spawn(async move {
            let res = match &base {
                Some(base) => send_edits(&client, base, &draft, ext_guards, lang).await,
                None => client
                    .create_automation(&draft.creation(target, ext_guards, lang))
                    .await
                    .map(|created| EditOutcome::Saved(Box::new(created))),
            };
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.edit_request_gen == edit_gen {
                        pane.finish_save(sent, sent_base, res, cx);
                    } else {
                        let name = sent_base.map_or(sent.name, |base| base.name);
                        pane.finish_closed_save(&name, res, cx);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn finish_save(
        &mut self,
        sent: AutomationDraft,
        base: Option<AutomationRecord>,
        res: Result<EditOutcome, desk_protocol::DeskError>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        self.saving = false;
        let (saved, done) = match (res, &base) {
            (Ok(EditOutcome::Clash { latest, labels }), Some(base)) => {
                let now = self.adopt_latest(base, *latest);
                self.editor_notice = Some(clash_message(
                    if now.is_empty() { &labels } else { &now },
                    lang,
                ));
                return;
            }
            (Ok(EditOutcome::Clash { .. }), None) => return,
            (Ok(EditOutcome::Invalid { latest, message }), Some(base)) => {
                let _ = self.adopt_latest(base, *latest);
                self.editor_notice = Some(message.to_string());
                return;
            }
            (Ok(EditOutcome::Invalid { message, .. }), None) => {
                self.editor_notice = Some(message.to_string());
                return;
            }
            (Ok(EditOutcome::Saved(saved)), Some(_)) => (
                Some(*saved),
                lang.text("자동화를 수정했습니다.", "Automation updated."),
            ),
            (Ok(EditOutcome::Saved(saved)), None) => (
                Some(*saved),
                lang.text("새 자동화를 만들었습니다.", "Automation created."),
            ),
            (Ok(EditOutcome::Unchanged), _) => (
                base.clone(),
                lang.text("바뀐 내용이 없습니다.", "Nothing changed."),
            ),
            (Err(err), Some(_)) if is_not_found_error(&err) => {
                self.leave_deleted(cx);
                return;
            }
            (Err(err), _) => {
                self.editor_notice = Some(err.to_string());
                return;
            }
        };
        match saved {
            Some(saved) if self.draft() != sent => {
                let ext_guards = extended_guards_allowed(self.capabilities.as_ref());
                let written = match &base {
                    Some(base) => with_edits(base, sent.edits(base, ext_guards, lang)),
                    None => saved.clone(),
                };
                let labels = self.adopt_latest(&written, saved);
                let mut text =
                    lang.text("저장을 누른 뒤에 더 입력한 내용은 아직 저장하지 않았습니다. 다시 저장해 주세요.", "What you typed after pressing Save is not saved yet. Save again.")
                        .to_string();
                if !labels.is_empty() {
                    text = format!("{text} {}", clash_message(&labels, lang));
                }
                self.editor_notice = Some(text);
                self.refresh(cx);
            }
            _ => {
                self.close_editor();
                self.status_message = Some(done.to_string());
                self.reload(cx);
            }
        }
    }

    fn finish_closed_save(
        &mut self,
        name: &str,
        res: Result<EditOutcome, desk_protocol::DeskError>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        let failure = match res {
            Ok(EditOutcome::Saved(_) | EditOutcome::Unchanged) => None,
            Ok(EditOutcome::Clash { .. }) => Some(lang_format!(
                lang,
                "닫은 자동화 '{name}'은(는) 다른 곳에서 먼저 바뀌어 저장하지 않았습니다.",
                "The closed automation '{name}' was not saved because it changed elsewhere first."
            )),
            Ok(EditOutcome::Invalid { message, .. }) => Some(lang_format!(
                lang,
                "닫은 자동화 '{name}'을(를) 저장하지 못했습니다: {message}",
                "Couldn't save the closed automation '{name}': {message}"
            )),
            Err(err) if is_not_found_error(&err) => Some(lang_format!(
                lang,
                "닫은 자동화 '{name}'이(가) 삭제되어 바꾼 내용을 저장하지 못했습니다.",
                "The closed automation '{name}' was deleted, so your changes were not saved."
            )),
            Err(err) => Some(lang_format!(
                lang,
                "닫은 자동화 '{name}'을(를) 저장하지 못했습니다: {err}",
                "Couldn't save the closed automation '{name}': {err}"
            )),
        };
        if let Some(failure) = failure {
            self.closed_failures.push(failure);
            self.status_message = None;
        }
        self.refresh(cx);
    }

    pub(crate) fn toggle_enabled(
        &mut self,
        id: String,
        next_enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .toggle_automation_enabled(&id, next_enabled)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => pane.reload(cx),
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn run_now(&mut self, id: String, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(client) = self.client.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        let pid = self.active_project_id.clone();
        self.busy = true;
        self.error_message = None;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = match pid.as_deref() {
                Some(project_id) => client
                    .trigger_automation_run(&id, Some(project_id))
                    .await
                    .map_err(|e| e.to_string()),
                None => match client.run_automation(&id).await {
                    Ok(val) => parse_run_automation_value(val, lang),
                    Err(e) => Err(e.to_string()),
                },
            };
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(RunAutomationOutcome::Started { run, session_id }) => {
                            pane.error_message = None;
                            pane.status_message =
                                Some(if session_id.is_some() || run.session_id.is_some() {
                                    lang_format!(pane.display_lang,
                                        "실행 시작됨 ({}) — 실행 기록에서 세션을 열 수 있습니다.", "Run started ({}) — open its session from the run history.",
                                        run.id
                                    )
                                } else {
                                    lang_format!(pane.display_lang, "실행 시작됨 ({})", "Run started ({})", run.id)
                                });
                            pane.reload(cx);
                        }
                        Ok(RunAutomationOutcome::Queued { run, .. }) => {
                            pane.error_message = None;
                            pane.status_message = Some(lang_format!(pane.display_lang, "대기열 추가됨 ({})", "Added to queue ({})", run.id));
                            pane.reload(cx);
                        }
                        Ok(RunAutomationOutcome::Skipped { run }) => {
                            pane.error_message = None;
                            pane.status_message = Some(lang_format!(pane.display_lang, "실행 건너뜀 ({})", "Run skipped ({})", run.id));
                            pane.reload(cx);
                        }
                        Ok(RunAutomationOutcome::Joined { session_id }) => {
                            pane.error_message = None;
                            pane.status_message = Some(lang_format!(pane.display_lang, "기존 세션 합류 ({session_id})", "Joined the existing session ({session_id})"));
                            pane.reload(cx);
                        }
                        Ok(RunAutomationOutcome::Conflict { .. }) => {
                            pane.error_message =
                                Some(pane.display_lang.text("이미 실행 중인 자동화 작업과 충돌했습니다.", "This automation is already running, so the request conflicted.").to_string());
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn duplicate_item(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .duplicate_automation(&id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(created) => {
                            pane.status_message = Some(lang_format!(
                                pane.display_lang,
                                "복제됨: {}",
                                "Duplicated: {}",
                                created.name
                            ));
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn delete_item(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        self.busy = true;
        let deleted_id = id.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .delete_automation(&id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            if pane
                                .editing
                                .as_ref()
                                .is_some_and(|auto| auto.id == deleted_id)
                            {
                                pane.close_editor();
                            }
                            pane.automations.retain(|item| item.id != deleted_id);
                            pane.status_message = Some(
                                pane.display_lang
                                    .text("자동화를 삭제했습니다.", "Automation deleted.")
                                    .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn cancel_run(&mut self, run_id: String, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .cancel_automation_run(&run_id)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(_) => {
                            pane.status_message = Some(
                                pane.display_lang
                                    .text("실행을 취소했습니다.", "Run canceled.")
                                    .to_string(),
                            );
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn toggle_project_setting(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let Some(client) = self.client.clone() else {
            return;
        };
        let Some(pid) = self.active_project_id.clone() else {
            return;
        };
        let ctx_gen = self.current_context_gen();
        self.busy = true;
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = client
                .set_project_automation_settings(&pid, enabled)
                .await
                .map_err(|e| e.to_string());
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            if let Ok(res) = rx.recv().await {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.busy = false;
                    match res {
                        Ok(ps) => {
                            pane.project_settings = Some(ps);
                            pane.status_message = Some(if enabled {
                                pane.display_lang
                                    .text(
                                        "이 프로젝트 자동화를 켰습니다.",
                                        "Automations are on for this project.",
                                    )
                                    .to_string()
                            } else {
                                pane.display_lang
                                    .text(
                                        "이 프로젝트 자동화를 일시 중지했습니다.",
                                        "Automations are paused for this project.",
                                    )
                                    .to_string()
                            });
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn exported(&self) -> Option<&SavedAutomations> {
        self.exported.as_ref()
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn is_busy(&self) -> bool {
        self.busy || self.transfer_busy
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn notices(&self) -> (Option<&str>, Option<&str>) {
        (
            self.status_message.as_deref(),
            self.error_message.as_deref(),
        )
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_export_folder(&mut self, folder: PathBuf) {
        self.export_folder = Some(folder);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn set_import_text(&mut self, text: &str) {
        set_composer(&mut self.import_composer, text);
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn save_export_observed(
        &mut self,
        cx: &mut Context<Self>,
    ) -> async_channel::Receiver<()> {
        let (done_tx, done_rx) = async_channel::bounded(1);
        self.save_export_inner(cx, Some(done_tx));
        done_rx
    }

    pub(crate) fn save_export(&mut self, cx: &mut Context<Self>) {
        self.save_export_inner(cx, None);
    }

    fn save_export_inner(
        &mut self,
        cx: &mut Context<Self>,
        done: Option<async_channel::Sender<()>>,
    ) {
        let lang = self.display_lang;
        if self.transfer_busy {
            return;
        }
        self.status_message = None;
        self.error_message = None;
        let Some(client) = self.client.clone() else {
            self.exported = None;
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        self.transfer_busy = true;
        self.exported = None;
        cx.notify();
        let gate = Arc::clone(&self.context_gate);
        let ctx_gen = self.current_context_gen();
        let folder = self.export_folder.clone();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let res = match client.export_automations().await {
                Ok(export) => {
                    let saved = tokio::task::spawn_blocking(move || {
                        save_automations_gated(folder.as_deref(), export, &gate, ctx_gen, lang)
                    })
                    .await;
                    match saved {
                        Ok(Ok(Some(saved))) => Ok(saved),
                        Ok(Ok(None)) => return,
                        Ok(Err(err)) => Err(err),
                        Err(err) => Err(lang_format!(
                            lang,
                            "파일을 저장하지 못했어요. ({err})",
                            "Couldn't save the file. ({err})"
                        )),
                    }
                }
                Err(err) => {
                    if *gate.lock().unwrap_or_else(|e| e.into_inner()) != ctx_gen {
                        return;
                    }
                    Err(err.to_string())
                }
            };
            let _ = tx.send(res).await;
        });
        cx.spawn(async move |this, cx| {
            let _done = done;
            match rx.recv().await {
                Ok(res) => {
                    let _ = this.update(cx, |pane, cx| {
                        if pane.current_context_gen() != ctx_gen {
                            return;
                        }
                        pane.transfer_busy = false;
                        match res {
                            Ok(saved) => {
                                if saved.count == 0 && !saved.skipped.is_empty() {
                                    pane.error_message = Some(saved.notice(pane.display_lang));
                                } else {
                                    pane.status_message = Some(saved.notice(pane.display_lang));
                                }
                                pane.exported = Some(saved);
                            }
                            Err(err) => pane.error_message = Some(err),
                        }
                        cx.notify();
                    });
                }
                Err(_) => {
                    let _ = this.update(cx, |pane, cx| {
                        if pane.current_context_gen() != ctx_gen {
                            return;
                        }
                        pane.transfer_busy = false;
                        cx.notify();
                    });
                }
            }
            drop(_done);
        })
        .detach();
    }

    fn copy_export_path(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        let Some(path) = self.exported.as_ref().and_then(|saved| saved.path.as_ref()) else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(path.display().to_string()));
        self.status_message = Some(
            lang.text("파일 경로를 복사했어요.", "File path copied.")
                .to_string(),
        );
        cx.notify();
    }

    pub(crate) fn execute_import_json(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.transfer_busy {
            return;
        }
        let typed = self.import_composer.text().trim().to_string();
        let json_payload = if is_absolute_zip_path(&typed) {
            None
        } else {
            match parse_import_automations_payload(&typed, lang).and_then(|_| {
                serde_json::from_str(&typed).map_err(|err| {
                    lang_format!(lang, "JSON 구문 오류: {err}", "JSON syntax error: {err}")
                })
            }) {
                Ok(payload) => Some(payload),
                Err(err) => {
                    self.error_message = Some(err);
                    cx.notify();
                    return;
                }
            }
        };
        self.status_message = None;
        let Some(client) = self.client.clone() else {
            self.error_message = Some(
                lang.text(
                    "Nara 서버에 연결되지 않았습니다.",
                    "Not connected to the Nara server.",
                )
                .to_string(),
            );
            cx.notify();
            return;
        };
        self.transfer_busy = true;
        self.error_message = None;
        cx.notify();
        let gate = Arc::clone(&self.context_gate);
        let ctx_gen = self.current_context_gen();
        let (tx, rx) = async_channel::bounded(1);
        self.runtime.spawn(async move {
            let raw_payload = match json_payload {
                Some(payload) => payload,
                None => {
                    let loaded =
                        tokio::task::spawn_blocking(move || saved_file_payload(&typed, lang)).await;
                    match loaded {
                        Ok(Some(Ok(payload))) => payload,
                        Ok(Some(Err(err))) => {
                            if *gate.lock().unwrap_or_else(|e| e.into_inner()) == ctx_gen {
                                let _ = tx.send(Err(err)).await;
                            }
                            return;
                        }
                        Ok(None) => {
                            if *gate.lock().unwrap_or_else(|e| e.into_inner()) == ctx_gen {
                                let _ = tx
                                    .send(Err(lang
                                        .text(
                                            "파일 경로가 올바르지 않습니다.",
                                            "The file path is not valid.",
                                        )
                                        .to_string()))
                                    .await;
                            }
                            return;
                        }
                        Err(err) => {
                            if *gate.lock().unwrap_or_else(|e| e.into_inner()) == ctx_gen {
                                let _ = tx
                                    .send(Err(lang_format!(
                                        lang,
                                        "파일을 읽지 못했어요. ({err})",
                                        "Couldn't read the file. ({err})"
                                    )))
                                    .await;
                            }
                            return;
                        }
                    }
                }
            };
            if *gate.lock().unwrap_or_else(|e| e.into_inner()) != ctx_gen {
                return;
            }
            let res = client
                .import_automations(&raw_payload)
                .await
                .map_err(|err| err.to_string())
                .and_then(|answer| import_result(&answer, lang));
            if *gate.lock().unwrap_or_else(|e| e.into_inner()) == ctx_gen {
                let _ = tx.send(res).await;
            }
        });
        cx.spawn(async move |this, cx| match rx.recv().await {
            Ok(res) => {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.transfer_busy = false;
                    match res {
                        Ok(notice) => {
                            set_composer(&mut pane.import_composer, "");
                            pane.status_message = Some(notice);
                            pane.active_tab = AutomationsTab::List;
                            pane.reload(cx);
                        }
                        Err(err) => pane.error_message = Some(err),
                    }
                    cx.notify();
                });
            }
            Err(_) => {
                let _ = this.update(cx, |pane, cx| {
                    if pane.current_context_gen() != ctx_gen {
                        return;
                    }
                    pane.transfer_busy = false;
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub(crate) fn paste(&mut self, text: &str, cx: &mut Context<Self>) {
        let Some(field) = self.typing_field() else {
            return;
        };
        self.composer_for_mut(field)
            .replace_text_in_range(None, text);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.typing_field() else {
            return;
        };
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            if ks.key.as_str() == "v"
                && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
            {
                self.paste(&text, cx);
                cx.stop_propagation();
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
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "delete" => {
                buf.delete();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "left" => {
                buf.move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                buf.move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                buf.move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                buf.move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn render_input_box(
        &self,
        id: &'static str,
        field: AutoField,
        placeholder: &'static str,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let focused = self.active_field == Some(field) && self.focus_handle.is_focused(window);
        let buf = self.composer_for(field);
        div()
            .id(id)
            .w_full()
            .min_w_0()
            .h(px(component_size::CONTROL_MD))
            .px(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border(px(border::FOCUS))
            .border_color(if focused {
                rgb(palette.ring)
            } else {
                panel_border(palette, false)
            })
            .overflow_hidden()
            .flex()
            .items_center()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.focus_field(field, window, cx);
                }),
            )
            .child(AutoFieldHook {
                pane: cx.entity().clone(),
                field,
                palette,
                placeholder,
                text: buf.text().to_string(),
                selected: buf.selected_range(),
                marked: buf.marked_range(),
                focused,
                caret_visible: focused && self.cursor_blink.sync_read_only(),
            })
    }

    fn render_top_bar(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.display_lang;
        let on_schedule = self.callbacks.on_open_schedule.clone();
        let mut tabs = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1U))
            .p(px(space::S0_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));

        for (ix, tab) in AutomationsTab::ALL.into_iter().enumerate() {
            let active = self.active_tab == tab;
            tabs = tabs.child(
                div()
                    .id(("auto-tab", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.surface_card)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab = tab;
                        cx.notify();
                    }))
                    .child(tab.label(lang)),
            );
        }

        let (cta_bg, cta_fg) = primary_action_style(palette, !self.busy);

        self.probe_children(
            "auto-top-bar",
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S2_5U))
                .bg(rgb(palette.surface_card))
                .border_b_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    self.probe_children(
                        "auto-top-left",
                        div()
                            .min_w(px(space::S9U + space::S9U + space::S7U))
                            .max_w_full()
                            .flex_1()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2_5U))
                            .child(
                                render_row_title_semibold(palette)
                                    .child(lang.text("자동화 관리", "Manage automations")),
                            )
                            .child(self.probe_children("auto-tabs", tabs)),
                    ),
                )
                .child(
                    self.probe_children(
                        "auto-top-actions",
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("auto-back-schedule-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_schedule())
                                    .child(lang.text("← 스케줄 달력", "← Schedule calendar")),
                            )
                            .child(
                                div()
                                    .id("auto-refresh-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| this.press_refresh(cx)))
                                    .child(icon_svg(
                                        IconName::Refresh,
                                        12.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    ))
                                    .child(lang.text("새로고침", "Refresh")),
                            )
                            .child(
                                div()
                                    .id("auto-new-btn")
                                    .px(px(space::S3U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .flex_shrink_0()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.active_tab = AutomationsTab::List;
                                        this.open_create_editor(cx);
                                    }))
                                    .child(lang.text("+ 새 자동화", "+ New automation")),
                            ),
                    ),
                ),
        )
    }

    fn render_project_settings_bar(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let project_label = self
            .active_project_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(lang.text("활성 프로젝트 없음", "No active project"));
        let enabled = self
            .project_settings
            .as_ref()
            .map(|s| s.enabled)
            .unwrap_or(true);
        let has_project = self.active_project_id.is_some();

        div()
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
            .gap(px(space::S2_5U))
            .child(
                render_fill_column_compact()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(lang, "프로젝트 자동화 설정 · {project_label}", "Project automation settings · {project_label}")),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(if !has_project {
                                lang.text("프로젝트를 선택하면 이 프로젝트의 자동화 실행 스위치를 제어할 수 있습니다.", "Select a project to control whether its automations run.")
                            } else if enabled {
                                lang.text("이 프로젝트의 예약·이벤트 자동화가 활성화되어 있습니다.", "Scheduled and event automations are on for this project.")
                            } else {
                                lang.text("이 프로젝트의 모든 자동화가 일시 중지되어 있습니다.", "All automations are paused for this project.")
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .flex_shrink_0()
                    .child(
                        status_pill(
                            palette,
                            if enabled { "●" } else { "○" },
                            if enabled { lang.text("켜짐", "On") } else { lang.text("멈춤", "Paused") },
                            if enabled {
                                StatusTone::Done
                            } else {
                                StatusTone::Refusal
                            },
                        )
                        .flex_shrink_0(),
                    )
                    .when(has_project, |d| {
                        d.child(
                            div()
                                .id("auto-project-toggle-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle_project_setting(!enabled, cx);
                                }))
                                .child(if enabled {
                                    lang.text("프로젝트 끄기", "Turn off for project")
                                } else {
                                    lang.text("프로젝트 켜기", "Turn on for project")
                                }),
                        )
                    }),
            )
    }

    fn render_note(&self, text: String) -> gpui::Div {
        div()
            .w_full()
            .min_w_0()
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .map(|note| self.show_text(note, text))
    }

    fn show_text(&self, el: gpui::Div, text: String) -> gpui::Div {
        el.when_some(self.layout_probe.clone(), |row, probe| {
            let text = text.clone();
            row.on_children_prepainted(move |children, _, _| {
                for bounds in children {
                    probe.borrow_mut().push((text.clone(), bounds));
                }
            })
        })
        .child(text)
    }

    fn render_kept_values(
        &self,
        auto: &AutomationRecord,
        palette: &'static ThemePalette,
    ) -> Option<gpui::Div> {
        let lang = self.display_lang;
        let kind = trigger_kind(&auto.trigger);
        let trigger = if self.draft_trigger_type != kind {
            String::new()
        } else {
            match kind {
                Some(TriggerKindFilter::Event) => {
                    kept_values(&auto.trigger, &["type", "event", "filter"], lang)
                }
                Some(_) => kept_values(&auto.trigger, &["type", CRON_KEYS[0], CRON_KEYS[1]], lang),
                None => kept_values(&auto.trigger, &[], lang),
            }
        };
        let action_kind = ActionKind::from_action(&auto.action);
        let action = if self.draft_action_kind != action_kind {
            String::new()
        } else {
            match action_kind {
                Some(ActionKind::Prompt | ActionKind::StartSession) => {
                    kept_values(&auto.action, &["type", prompt_key(&auto.action)], lang)
                }
                Some(ActionKind::MessagePm) => {
                    kept_values(&auto.action, &["type", "message"], lang)
                }
                Some(ActionKind::Triage) => {
                    kept_values(&auto.action, &["type", "instructions", "policy"], lang)
                }
                None => kept_values(&auto.action, &[], lang),
            }
        };
        let guards = if extended_guards_allowed(self.capabilities.as_ref()) {
            kept_values(
                &auto.guards,
                &[
                    "overlapPolicy",
                    "maxConcurrent",
                    "maxPerDay",
                    "quietHours",
                    "catchUpMissed",
                ],
                lang,
            )
        } else {
            kept_values(&auto.guards, &["overlapPolicy"], lang)
        };
        let rows = [
            (lang.text("조건", "Condition"), trigger),
            (lang.text("동작", "Action"), action),
            (
                lang.text("대상", "Target"),
                kept_values(&auto.target, &[], lang),
            ),
            (lang.text("보호 설정", "Safeguards"), guards),
        ];
        rows.iter().any(|(_, value)| !value.is_empty()).then(|| {
            div()
                .w_full()
                .min_w_0()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(
                    self.render_note(
                        lang.text("아래 값은 이 화면에서 고칠 수 없습니다. 저장해도 그대로 남습니다.", "These values can't be edited on this screen. Saving keeps them as they are.")
                            .to_string(),
                    )
                    .text_color(rgb(palette.fg3)),
                )
                .children(rows.into_iter().filter(|(_, value)| !value.is_empty()).map(
                    |(label, value)| {
                        self.render_note(format!("{label} — {value}"))
                            .text_color(rgb(palette.fg2))
                    },
                ))
        })
    }

    fn render_editor_card(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let title = if self.editing.is_some() {
            lang.text("자동화 수정", "Edit automation")
        } else {
            lang.text("새 자동화 만들기", "New automation")
        };
        let (save_bg, save_fg) = primary_action_style(palette, !self.saving);

        let mut trig_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, kind) in [
            TriggerKindFilter::Manual,
            TriggerKindFilter::Cron,
            TriggerKindFilter::Event,
        ]
        .into_iter()
        .enumerate()
        {
            let selected = self.draft_trigger_type == Some(kind);
            trig_row = trig_row.child(
                div()
                    .id(("auto-draft-trigger", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_trigger(kind, cx);
                    }))
                    .child(kind.label(lang)),
            );
        }

        let mut card =
            div()
                .w_full()
                .p(px(space::S3_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(palette.active_border())
                .flex()
                .flex_col()
                .gap(px(space::S2_5U))
                .child(
                    render_wrap_row_between()
                        .child(
                            div()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(title),
                        )
                        .child(
                            div()
                                .id("auto-draft-enabled")
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::PILL))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg2))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.flip_enabled(cx);
                                }))
                                .child(match (self.editing.is_some(), self.draft_enabled) {
                                    (true, true) => lang.text("활성화: 켜짐", "Enabled: on"),
                                    (true, false) => lang.text("활성화: 꺼짐", "Enabled: off"),
                                    (false, true) => lang
                                        .text("생성 후 활성화: 켜짐", "Enable after creating: on"),
                                    (false, false) => lang
                                        .text("생성 후 활성화: 꺼짐", "Enable after creating: off"),
                                }),
                        ),
                )
                .child(self.render_input_box(
                    "auto-field-name",
                    AutoField::Name,
                    lang.text(
                        "자동화 이름 (예: 야간 회귀 점검)",
                        "Automation name (e.g. nightly regression check)",
                    ),
                    window,
                    palette,
                    cx,
                ))
                .child(self.render_input_box(
                    "auto-field-desc",
                    AutoField::Description,
                    lang.text("설명 (선택)", "Description (optional)"),
                    window,
                    palette,
                    cx,
                ))
                .child(trig_row);

        let locked = self.edit_loading || self.saving;
        if self.draft_trigger_type == Some(TriggerKindFilter::Cron) {
            card = card.child(self.render_input_box(
                "auto-field-cron",
                AutoField::Cron,
                lang.text(
                    "Cron 표현식 (예: 0 9 * * 1-5)",
                    "Cron expression (e.g. 0 9 * * 1-5)",
                ),
                window,
                palette,
                cx,
            ));
        }

        if self.draft_trigger_type == Some(TriggerKindFilter::Event) {
            let mut event_row = div().flex().flex_wrap().items_center().gap(px(space::S1U));
            for (ix, ev) in AUTOMATION_EVENT_KINDS.iter().copied().enumerate() {
                let selected = canonical_automation_event_name(&self.draft_event) == ev;
                event_row = event_row.child(
                    div()
                        .id(("auto-draft-event", ix))
                        .px(px(space::S2U))
                        .py(px(space::S1U))
                        .rounded(px(radius::PILL))
                        .bg(if selected {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if selected {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                        .whitespace_nowrap()
                        .when(!locked, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.pick_event(ev, cx);
                                }))
                        })
                        .child(format!("{} ({ev})", event_label(ev, lang))),
                );
            }
            card = card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(lang.text("실행 이벤트", "Trigger event")),
                    )
                    .child(event_row),
            );
            for key in event_filter_fields(&self.draft_event) {
                if let Some(field) = filter_field_for_key(key) {
                    let id = match field {
                        AutoField::FilterLabels => "auto-field-filter-labels",
                        AutoField::FilterAuthors => "auto-field-filter-authors",
                        AutoField::FilterBranches => "auto-field-filter-branches",
                        _ => continue,
                    };
                    card = card.child(self.render_input_box(
                        id,
                        field,
                        filter_field_label(key, lang),
                        window,
                        palette,
                        cx,
                    ));
                }
            }
        }

        let mut action_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, kind) in ActionKind::ALL.into_iter().enumerate() {
            let selected = self.draft_action_kind == Some(kind);
            action_row = action_row.child(
                div()
                    .id(("auto-draft-action", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .when(!locked, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_action(kind, cx);
                            }))
                    })
                    .child(kind.label(lang)),
            );
        }
        card = card.child(
            div()
                .w_full()
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(lang.text("동작 종류", "Action type")),
                )
                .child(action_row),
        );

        if self.shows_prompt() {
            card = card.child(self.render_input_box(
                "auto-field-prompt",
                AutoField::Prompt,
                lang.text("실행 프롬프트 / 지시사항", "Prompt / instructions"),
                window,
                palette,
                cx,
            ));
        }

        if self.draft_action_kind == Some(ActionKind::MessagePm) {
            card = card.child(self.render_input_box(
                "auto-field-message",
                AutoField::Message,
                lang.text("PM에게 보낼 메시지", "Message for the PM"),
                window,
                palette,
                cx,
            ));
        }

        if self.draft_action_kind == Some(ActionKind::Triage) {
            let mut policy_row = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U));
            for (ix, (flag, label, on)) in [
                (
                    "comment",
                    lang.text("이슈에 댓글 달기", "Comment on the issue"),
                    self.draft_triage_comment,
                ),
                (
                    "closeRejected",
                    lang.text("거절된 이슈 닫기", "Close rejected issues"),
                    self.draft_triage_close_rejected,
                ),
                (
                    "autoStart",
                    lang.text("준비된 이슈 자동 시작", "Start ready issues automatically"),
                    self.draft_triage_auto_start,
                ),
            ]
            .into_iter()
            .enumerate()
            {
                policy_row = policy_row.child(
                    div()
                        .id(("auto-draft-triage-policy", ix))
                        .px(px(space::S2_5U))
                        .py(px(space::S1U))
                        .rounded(px(radius::PILL))
                        .bg(if on {
                            palette.tint_bg(palette.done)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if on {
                            palette.tint_border(palette.done)
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(if on { palette.done } else { palette.fg3 }))
                        .whitespace_nowrap()
                        .when(!locked, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.flip_triage_flag(flag, cx);
                                }))
                        })
                        .child(if on {
                            format!("● {label}")
                        } else {
                            format!("○ {label}")
                        }),
                );
            }
            card = card.child(policy_row).child(self.render_input_box(
                "auto-field-instructions",
                AutoField::Instructions,
                lang.text("분류 지침 (선택)", "Triage guidelines (optional)"),
                window,
                palette,
                cx,
            ));
        }

        let mut overlap_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, policy) in AUTOMATION_OVERLAP_POLICIES.iter().copied().enumerate() {
            let selected = self.draft_overlap_policy == policy;
            overlap_row = overlap_row.child(
                div()
                    .id(("auto-draft-overlap", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(if selected { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .when(!locked, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_overlap_policy(policy, cx);
                            }))
                    })
                    .child(overlap_policy_label(policy, lang)),
            );
        }

        let mut guards_box = div()
            .w_full()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::XS3))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child(lang.text(
                        "보호 설정 (중복 실행 방지)",
                        "Safeguards (prevent duplicate runs)",
                    )),
            )
            .child(overlap_row);

        if extended_guards_allowed(self.capabilities.as_ref()) {
            let quiet_on = self.draft_guard_quiet_enabled;
            let catch_up_on = self.draft_guard_catch_up_missed;
            guards_box = guards_box
                .child(self.render_input_box(
                    "auto-field-guard-max-concurrent",
                    AutoField::GuardMaxConcurrent,
                    lang.text(
                        "동시 실행 상한 (정수 ≥ 1, 비우면 기본값)",
                        "Concurrent run limit (whole number ≥ 1, empty for default)",
                    ),
                    window,
                    palette,
                    cx,
                ))
                .child(self.render_input_box(
                    "auto-field-guard-max-per-day",
                    AutoField::GuardMaxPerDay,
                    lang.text(
                        "하루 최대 실행 수 (정수 ≥ 1, 비우면 무제한)",
                        "Daily run limit (whole number ≥ 1, empty for no limit)",
                    ),
                    window,
                    palette,
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .id("auto-draft-guard-quiet")
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::PILL))
                                .bg(if quiet_on {
                                    palette.tint_bg(palette.done)
                                } else {
                                    rgb(palette.surface_card)
                                })
                                .border_1()
                                .border_color(if quiet_on {
                                    palette.tint_border(palette.done)
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(if quiet_on { palette.done } else { palette.fg3 }))
                                .whitespace_nowrap()
                                .when(!locked, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.flip_quiet_hours(cx);
                                    }))
                                })
                                .child(if quiet_on {
                                    lang.text("● 조용한 시간 켜짐", "● Quiet hours on")
                                } else {
                                    lang.text("○ 조용한 시간 꺼짐", "○ Quiet hours off")
                                }),
                        )
                        .child(
                            div()
                                .id("auto-draft-guard-catch-up")
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::PILL))
                                .bg(if catch_up_on {
                                    palette.tint_bg(palette.done)
                                } else {
                                    rgb(palette.surface_card)
                                })
                                .border_1()
                                .border_color(if catch_up_on {
                                    palette.tint_border(palette.done)
                                } else {
                                    rgba(palette.line)
                                })
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(if catch_up_on {
                                    palette.done
                                } else {
                                    palette.fg3
                                }))
                                .whitespace_nowrap()
                                .when(!locked, |d| {
                                    d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                        this.flip_catch_up(cx);
                                    }))
                                })
                                .child(if catch_up_on {
                                    lang.text("● 놓친 실행 보충", "● Catch up missed runs")
                                } else {
                                    lang.text("○ 놓친 실행 건너뜀", "○ Skip missed runs")
                                }),
                        ),
                );
            if quiet_on {
                guards_box = guards_box
                    .child(self.render_input_box(
                        "auto-field-guard-quiet-start",
                        AutoField::GuardQuietStart,
                        lang.text(
                            "조용한 시간 시작 (HH:MM, 예: 22:00)",
                            "Quiet hours start (HH:MM, e.g. 22:00)",
                        ),
                        window,
                        palette,
                        cx,
                    ))
                    .child(self.render_input_box(
                        "auto-field-guard-quiet-end",
                        AutoField::GuardQuietEnd,
                        lang.text(
                            "조용한 시간 종료 (HH:MM, 예: 07:00)",
                            "Quiet hours end (HH:MM, e.g. 07:00)",
                        ),
                        window,
                        palette,
                        cx,
                    ));
            }
        }
        card = card.child(guards_box);

        if let Some(auto) = &self.editing {
            if let Some(kind) = self.draft_trigger_type
                && trigger_kind(&auto.trigger) != Some(kind)
            {
                card = card.child(
                    self.render_note(lang_format!(
                        lang,
                        "저장하면 지금 조건({})이 새 조건({})으로 바뀝니다.",
                        "Saving replaces the current condition ({}) with the new one ({}).",
                        kept_values(&auto.trigger, &[], lang),
                        format_trigger_summary(
                            &new_trigger(kind, self.cron_composer.text().trim(), &self.draft_event),
                            lang
                        )
                    ))
                    .text_color(rgb(palette.needs)),
                );
            }
            card = card.children(self.render_kept_values(auto, palette));
        }

        card.child(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .justify_end()
                .gap(px(space::S2U))
                .when(self.edit_loading, |d| {
                    d.child(
                        div()
                            .id("auto-editor-loading")
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(lang.text(
                                "최신 자동화 정의를 불러오는 중…",
                                "Loading the latest automation definition…",
                            )),
                    )
                })
                .child(
                    div()
                        .id("auto-editor-cancel")
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.close_editor();
                            cx.notify();
                        }))
                        .child(lang.text("취소", "Cancel")),
                )
                .child(
                    div()
                        .id("auto-editor-save")
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::MD))
                        .bg(save_bg)
                        .text_color(save_fg)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .whitespace_nowrap()
                        .when(!self.edit_loading && !self.saving, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.save_editor(cx)))
                        })
                        .child(if self.edit_loading {
                            lang.text("불러오는 중…", "Loading…")
                        } else {
                            lang.text("저장", "Save")
                        }),
                ),
        )
    }

    fn render_list_tab(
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
            .gap(px(space::S3U))
            .child(self.render_project_settings_bar(palette, cx));

        if self.editor_open {
            col = col.child(self.render_editor_card(window, palette, cx));
        }

        let mut filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, f) in TriggerKindFilter::ALL.into_iter().enumerate() {
            let active = self.trigger_filter == f;
            filter_row = filter_row.child(
                div()
                    .id(("auto-trig-filter", ix))
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.trigger_filter = f;
                        cx.notify();
                    }))
                    .child(f.label(lang)),
            );
        }
        col = col.child(self.probe_children("auto-trig-filters", filter_row));

        let visible: Vec<&AutomationRecord> = self
            .automations
            .iter()
            .filter(|a| self.trigger_filter.matches(&a.trigger))
            .collect();

        if visible.is_empty() {
            col = col.child(
                div()
                    .w_full()
                    .p(px(space::legacy::PX28))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(lang.text("등록된 자동화가 없습니다.", "No automations yet.")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(
                                lang.text("상단의 + 새 자동화 버튼으로 예약 또는 수동 자동화를 추가하세요.", "Use + New automation at the top to add a scheduled or manual automation."),
                            ),
                    ),
            );
            return col;
        }

        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        for (ix, auto) in visible.into_iter().enumerate() {
            let id_toggle = auto.id.clone();
            let id_run = auto.id.clone();
            let id_dup = auto.id.clone();
            let id_del = auto.id.clone();
            let auto_edit = auto.clone();
            let next_enabled = !auto.enabled;
            let trig_summary = format_trigger_summary(&auto.trigger, lang);
            let desc = auto
                .description
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(lang.text("설명 없음", "No description"))
                .to_string();

            col = col.child(
                div()
                    .id(("auto-row", ix))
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
                    .gap(px(space::S2_5U))
                    .child(
                        render_fill_column_dense()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(auto.name.clone()),
                                    )
                                    .child(
                                        status_pill(
                                            palette,
                                            if auto.enabled { "●" } else { "○" },
                                            if auto.enabled {
                                                lang.text("활성", "On")
                                            } else {
                                                lang.text("비활성", "Off")
                                            },
                                            if auto.enabled {
                                                StatusTone::Done
                                            } else {
                                                StatusTone::Idle
                                            },
                                        )
                                        .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .px(px(space::legacy::PX7))
                                            .py(px(space::S0_5U))
                                            .rounded(px(radius::PILL))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .font_family(MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::XS3))
                                            .text_color(rgb(palette.fg3))
                                            .whitespace_nowrap()
                                            .flex_shrink_0()
                                            .child(trig_summary),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(desc),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::legacy::PX5))
                            .child(
                                div()
                                    .id(("auto-run-now", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_now(id_run.clone(), cx);
                                    }))
                                    .child(lang.text("지금 실행", "Run now")),
                            )
                            .child(
                                div()
                                    .id(("auto-toggle", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_enabled(id_toggle.clone(), next_enabled, cx);
                                    }))
                                    .child(if auto.enabled {
                                        lang.text("끄기", "Turn off")
                                    } else {
                                        lang.text("켜기", "Turn on")
                                    }),
                            )
                            .child(
                                div()
                                    .id(("auto-edit", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_edit_editor(&auto_edit, cx);
                                    }))
                                    .child(lang.text("편집", "Edit")),
                            )
                            .child(
                                div()
                                    .id(("auto-dup", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.duplicate_item(id_dup.clone(), cx);
                                    }))
                                    .child(lang.text("복제", "Duplicate")),
                            )
                            .child(
                                div()
                                    .id(("auto-del", ix))
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::SM))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(danger_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.delete_item(id_del.clone(), cx);
                                    }))
                                    .child(lang.text("삭제", "Delete")),
                            ),
                    ),
            );
        }
        col
    }

    fn render_runs_tab(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> gpui::Div {
        let lang = self.display_lang;
        let mut filter_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U));
        for (ix, f) in RunStatusFilter::ALL.into_iter().enumerate() {
            let active = self.run_filter == f;
            filter_row = filter_row.child(
                div()
                    .id(("auto-run-filter", ix))
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.run_filter = f;
                        cx.notify();
                    }))
                    .child(f.label(lang)),
            );
        }

        let mut col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(self.probe_children("auto-run-filters", filter_row));

        if upcoming_allowed(self.capabilities.as_ref()) {
            let mut upcoming_box = div()
                .id("auto-upcoming-section")
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang_format!(
                            lang,
                            "예정된 실행 ({})",
                            "Upcoming runs ({})",
                            self.upcoming.len()
                        )),
                );
            if let Some(ref err) = self.upcoming_error {
                upcoming_box = upcoming_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child(err.clone()),
                );
            } else if self.upcoming.is_empty() {
                upcoming_box = upcoming_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(lang.text(
                            "예정된 자동화 실행이 없습니다.",
                            "No upcoming automation runs.",
                        )),
                );
            } else {
                for (ux, item) in self.upcoming.iter().enumerate() {
                    let (name, at, skipped) = format_upcoming_entry_label(item, lang);
                    let trailing = div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child(at),
                        )
                        .when(skipped, |d| {
                            d.child(status_pill(
                                palette,
                                "•",
                                lang.text("건너뜀 예정", "Will be skipped"),
                                StatusTone::Idle,
                            ))
                        })
                        .into_any_element();
                    upcoming_box =
                        upcoming_box.child(div().id(("auto-upcoming-row", ux)).w_full().child(
                            nara_cal_with_slots(
                                NaraCalItem {
                                    day_label: String::new(),
                                    time_label: String::new(),
                                    summary: name,
                                    state: if skipped {
                                        PartState::Done
                                    } else {
                                        PartState::Waiting
                                    },
                                },
                                false,
                                Some(trailing),
                                palette,
                            ),
                        ));
                }
            }
            col = col.child(upcoming_box);
        }

        let visible: Vec<&AutomationRunRecord> = self
            .runs
            .iter()
            .filter(|r| self.run_filter.matches(&r.status))
            .collect();

        if visible.is_empty() {
            return col.child(
                div()
                    .w_full()
                    .p(px(space::legacy::PX28))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .text_center()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("표시할 실행 이력이 없습니다.", "No run history to show.")),
            );
        }

        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        for (ix, run) in visible.into_iter().enumerate() {
            let (status_label, tone) = run_status_badge(&run.status, lang);
            let can_cancel = matches!(
                run.status.trim().to_ascii_lowercase().as_str(),
                "queued" | "running"
            );
            let run_id_cancel = run.id.clone();
            let detail = run
                .skip_reason
                .as_deref()
                .or_else(|| {
                    run.error
                        .as_ref()
                        .and_then(|e| e.get("message"))
                        .and_then(Value::as_str)
                })
                .unwrap_or(&run.work_key)
                .to_string();
            let session_id = run.session_id.clone();
            let open_session_cb = self.callbacks.on_open_session.clone();

            let flow_steps = match run.status.trim().to_ascii_lowercase().as_str() {
                "running" => Some([
                    NaraFlowStep {
                        label: lang.text("대기", "Queued").to_string(),
                        owner: run.triggered_by.clone(),
                        state: PartState::Done,
                    },
                    NaraFlowStep {
                        label: lang.text("실행", "Run").to_string(),
                        owner: lang.text("자동화", "Automation").to_string(),
                        state: PartState::Running,
                    },
                    NaraFlowStep {
                        label: lang.text("완료", "Done").to_string(),
                        owner: lang.text("결과", "Result").to_string(),
                        state: PartState::Idle,
                    },
                ]),
                "failed" | "error" => Some([
                    NaraFlowStep {
                        label: lang.text("대기", "Queued").to_string(),
                        owner: run.triggered_by.clone(),
                        state: PartState::Done,
                    },
                    NaraFlowStep {
                        label: lang.text("실행", "Run").to_string(),
                        owner: lang.text("자동화", "Automation").to_string(),
                        state: PartState::Failed,
                    },
                    NaraFlowStep {
                        label: lang.text("완료", "Done").to_string(),
                        owner: lang.text("결과", "Result").to_string(),
                        state: PartState::Idle,
                    },
                ]),
                _ => None,
            };

            col = col.child(
                div()
                    .id(("auto-run-row", ix))
                    .w_full()
                    .p(px(space::legacy::PX11))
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
                        render_fill_column_dense()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        status_pill(palette, "•", status_label, tone)
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        div()
                                            .truncate()
                                            .text_size(px(type_scale::UI))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(run.purpose.clone()),
                                    ),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!(
                                        "{} · {} · {}",
                                        run.triggered_by, run.started_at, detail
                                    )),
                            )
                            .when_some(flow_steps, |d, steps| {
                                d.child(
                                    div().pt(px(space::S1_5U)).child(nara_flow(&steps, palette)),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .when_some(session_id, |d, sid| {
                                d.child(
                                    div()
                                        .id(("auto-run-open-session", ix))
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| open_session_cb(sid.clone()))
                                        .child(lang.text("세션 열기 →", "Open session →")),
                                )
                            })
                            .when(can_cancel, |d| {
                                d.child(
                                    div()
                                        .id(("auto-run-cancel", ix))
                                        .px(px(space::legacy::PX9))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(danger_bg)
                                        .border_1()
                                        .border_color(danger_border)
                                        .text_size(px(type_scale::XS2))
                                        .text_color(danger_fg)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.cancel_run(run_id_cancel.clone(), cx);
                                        }))
                                        .child(lang.text("실행 취소", "Cancel run")),
                                )
                            }),
                    ),
            );
        }
        col
    }

    fn render_import_export_tab(
        &self,
        window: &mut Window,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let lang = self.display_lang;
        let (cta_bg, cta_fg) = primary_action_style(palette, !self.transfer_busy);
        let lines = self
            .exported
            .as_ref()
            .map(|saved| saved.lines(lang))
            .filter(|lines| !lines.is_empty())
            .unwrap_or_else(|| {
                vec![
                    lang.text(
                        "모든 자동화를 ZIP 파일 하나로 묶어 다운로드 폴더에 저장해요.",
                        "Saves every automation as one ZIP file in the Downloads folder.",
                    )
                    .to_string(),
                ]
            });
        let has_file = self
            .exported
            .as_ref()
            .is_some_and(|saved| saved.path.is_some());

        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_surface_card_column(palette)
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(lang.text("자동화 내보내기", "Export automations")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(space::S1_5U))
                                    .child(
                                        div()
                                            .id("auto-export-fetch")
                                            .px(px(space::S2_5U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(if self.transfer_busy {
                                                palette.fg3
                                            } else {
                                                palette.fg
                                            }))
                                            .whitespace_nowrap()
                                            .when(!self.transfer_busy, |d| d.cursor_pointer())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.save_export(cx);
                                            }))
                                            .child(lang.text("파일로 저장", "Save to file")),
                                    )
                                    .children(has_file.then(|| {
                                        div()
                                            .id("auto-export-copy")
                                            .px(px(space::S2_5U))
                                            .py(px(space::legacy::PX4_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.copy_export_path(cx);
                                            }))
                                            .child(lang.text("경로 복사", "Copy path"))
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_h_0()
                            .max_h(px(dim::legacy::D160))
                            .p(px(space::S2_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .id("auto-export-result")
                            .overflow_y_scroll()
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg2))
                            .children(
                                lines
                                    .into_iter()
                                    .map(|line| div().w_full().min_w_0().child(line)),
                            ),
                    ),
            )
            .child(
                render_surface_card_column(palette)
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("자동화 가져오기", "Import automations")),
                    )
                    .child(self.render_input_box(
                        "auto-field-import",
                        AutoField::ImportJson,
                        lang.text(
                            "저장한 ZIP 파일의 전체 경로나 자동화 JSON을 붙여 넣어 주세요.",
                            "Paste the full path of a saved ZIP file or the automation JSON.",
                        ),
                        window,
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .justify_end()
                            .gap(px(space::S1_5U))
                            .child(
                                div()
                                    .id("auto-import-paste-btn")
                                    .px(px(space::S2_5U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(txt) =
                                            cx.read_from_clipboard().and_then(|c| c.text())
                                        {
                                            set_composer(&mut this.import_composer, &txt);
                                            cx.notify();
                                        }
                                    }))
                                    .child(lang.text("클립보드 붙여넣기", "Paste clipboard")),
                            )
                            .child(
                                div()
                                    .id("auto-import-submit-btn")
                                    .px(px(space::S3U))
                                    .py(px(space::legacy::PX5))
                                    .rounded(px(radius::MD))
                                    .bg(cta_bg)
                                    .text_color(cta_fg)
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.execute_import_json(cx);
                                    }))
                                    .child(lang.text("가져오기 실행", "Import")),
                            ),
                    ),
            )
    }
}

impl CursorBlink {
    fn sync_read_only(&self) -> bool {
        true
    }
}

impl Focusable for AutomationsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AutomationsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.typing_field()?;
        self.composer_for_mut(field)
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.typing_field()?;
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
        let field = self.typing_field()?;
        self.composer_for(field).marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.typing_field() {
            self.composer_for_mut(field).unmark_text();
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
        let Some(field) = self.typing_field() else {
            return;
        };
        self.composer_for_mut(field)
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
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
        let Some(field) = self.typing_field() else {
            return;
        };
        self.composer_for_mut(field).replace_and_mark_text_in_range(
            range_utf16,
            &new_text.replace('\n', " "),
            new_selected_range,
        );
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let ix = self.active_field.map(Self::field_index).unwrap_or(0);
        let base = self.field_bounds[ix].unwrap_or(element_bounds);
        let x = self.field_caret_x[ix].unwrap_or_else(|| base.left() + px(space::S1U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1U)),
            size(px(space::S3U), px(space::S5U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for AutomationsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.display_lang;
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let body_content = match self.active_tab {
            AutomationsTab::List => self.render_list_tab(window, palette, cx),
            AutomationsTab::Runs => self.render_runs_tab(palette, cx),
            AutomationsTab::ImportExport => self.render_import_export_tab(window, palette, cx),
        };

        let padded_body = div()
            .w_full()
            .max_w(px(dim::legacy::D960))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(body_content);

        let mut root = div()
            .id("automations-pane")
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

        let closed_failures: Vec<String> = self
            .closed_failures
            .iter()
            .map(|failure| {
                lang_format!(
                    lang,
                    "{failure} 새로고침을 누르면 이 알림이 사라집니다.",
                    "{failure} Press Refresh to dismiss this notice."
                )
            })
            .collect();
        for err in self
            .editor_notice
            .iter()
            .chain(&closed_failures)
            .chain(&self.error_message)
        {
            let banner = div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S2U))
                .bg(danger_bg)
                .border_b_1()
                .border_color(danger_border)
                .text_size(px(type_scale::XS2))
                .text_color(danger_fg);
            root = root.child(self.show_text(banner, err.clone()));
        }
        if self.editor_notice.is_none()
            && self.error_message.is_none()
            && let Some(msg) = &self.status_message
        {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S4U))
                    .py(px(space::S2U))
                    .bg(palette.tint_bg(palette.done))
                    .border_b_1()
                    .border_color(palette.tint_border(palette.done))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.done))
                    .child(msg.clone()),
            );
        }

        root.child(
            render_fill_column().child(render_centered_block_scroll_viewport(
                "automations-main-scroll",
                &self.main_scroll,
                16.0,
                16.0,
                16.0,
                padded_body,
            )),
        )
    }
}

struct AutoFieldHook {
    pane: Entity<AutomationsPane>,
    field: AutoField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    caret_visible: bool,
}

impl IntoElement for AutoFieldHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for AutoFieldHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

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
        style.size.height = px(space::S6U).into();
        (window.request_layout(style, [], cx), ())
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
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.replace('\n', " ").into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(type_scale::FONT_SANS);
        let mut runs = Vec::new();
        if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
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
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(border::THICK),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                runs.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
        } else {
            runs.push(TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + shaped.x_for_index(cursor_utf8);
        let ix = AutomationsPane::field_index(self.field);
        self.pane.update(cx, |pane, _| {
            pane.field_bounds[ix] = Some(bounds);
            pane.field_caret_x[ix] = Some(caret_x);
            if let Some(probe) = &pane.layout_probe {
                probe
                    .borrow_mut()
                    .push((format!("auto-field:{:?}", self.field), bounds));
            }
        });
        Some(shaped)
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
            if let Some(line) = prepaint.take() {
                let origin = gpui::point(bounds.left(), bounds.top() + px(space::legacy::PX3));
                let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
                if self.caret_visible {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(self.text.len())
                    };
                    let caret_x = bounds.left() + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(caret_x, bounds.top() + px(space::S0_5U)),
                            size(px(space::legacy::PX1_5), px(space::legacy::PX18)),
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
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_import_accepts_bundle_array_and_single_object() {
        let bundle = r#"{"automations":[{"name":"Nightly","enabled":true,"trigger":{"type":"cron","cron":"0 9 * * *"}}]}"#;
        let parsed = parse_import_automations_payload(bundle, NaraDisplayLang::Ko).unwrap();
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].name, "Nightly");
        assert!(parsed[0].enabled);

        let single = r#"{"name":"One","trigger":{"type":"manual"}}"#;
        let single_parsed = parse_import_automations_payload(single, NaraDisplayLang::Ko).unwrap();
        assert_eq!(single_parsed.len(), 1);
        assert_eq!(single_parsed[0].name, "One");

        assert!(parse_import_automations_payload("", NaraDisplayLang::Ko).is_err());
        assert!(
            parse_import_automations_payload(r#"{"automations":[]}"#, NaraDisplayLang::Ko).is_err()
        );
    }

    #[test]
    fn trigger_and_run_filters_classify_variants_cleanly() {
        assert!(TriggerKindFilter::Cron.matches(&json!({ "type": "cron", "cron": "* * * * *" })));
        assert!(!TriggerKindFilter::Event.matches(&json!({ "type": "cron" })));
        assert!(RunStatusFilter::Failed.matches("cancelled"));
        assert!(RunStatusFilter::Running.matches("running"));
        assert_eq!(run_status_badge("queued", NaraDisplayLang::Ko).0, "대기 중");
    }

    #[test]
    fn upcoming_capability_gate_fails_closed() {
        let mut caps = Capabilities {
            schema: 1,
            items: std::collections::BTreeMap::new(),
            ..Default::default()
        };
        assert!(!upcoming_allowed(None));
        assert!(!upcoming_allowed(Some(&caps)));
        caps.items.insert(
            "automations.upcoming".to_string(),
            desk_protocol::CapabilityState::Unavailable {
                reason: desk_protocol::CapabilityUnavailableReason::NotBuilt,
            },
        );
        assert!(!upcoming_allowed(Some(&caps)));
        caps.items.insert(
            "automations.upcoming".to_string(),
            desk_protocol::CapabilityState::Available,
        );
        assert!(upcoming_allowed(Some(&caps)));
    }

    #[test]
    fn parse_run_automation_value_handles_outcomes_and_bare_runs() {
        let started = json!({
            "status": "started",
            "sessionId": "s-1",
            "run": { "id": "r-1", "automationId": "a-1", "status": "running" }
        });
        assert!(matches!(
            parse_run_automation_value(started, NaraDisplayLang::Ko).unwrap(),
            RunAutomationOutcome::Started { .. }
        ));
        let conflict = json!({ "status": "conflict", "existing": [] });
        assert!(matches!(
            parse_run_automation_value(conflict, NaraDisplayLang::Ko).unwrap(),
            RunAutomationOutcome::Conflict { .. }
        ));
        let bare = json!({ "id": "r-2", "automationId": "a-1", "status": "running" });
        assert!(matches!(
            parse_run_automation_value(bare, NaraDisplayLang::Ko).unwrap(),
            RunAutomationOutcome::Started { .. }
        ));
        assert!(parse_run_automation_value(json!("invalid"), NaraDisplayLang::Ko).is_err());
        let (name, at, skipped) = format_upcoming_entry_label(
            &json!({
                "name": "Morning Sync",
                "at": "2026-12-22T09:00:00Z",
                "skipped": true
            }),
            NaraDisplayLang::Ko,
        );
        assert_eq!(name, "Morning Sync");
        assert_eq!(at, "2026-12-22T09:00:00Z");
        assert!(skipped);
    }

    #[test]
    fn event_trigger_defaults_to_canonical_and_summarizes_filters() {
        let created = new_trigger(
            TriggerKindFilter::Event,
            DEFAULT_CRON,
            DEFAULT_AUTOMATION_EVENT,
        );
        assert_eq!(
            created,
            json!({ "type": "event", "event": "pr.checks_failed" })
        );
        assert_eq!(
            format_trigger_summary(
                &json!({ "type": "event", "event": "github.issue.opened" }),
                NaraDisplayLang::Ko
            ),
            "이벤트 · issue.opened"
        );
        assert_eq!(
            format_trigger_summary(
                &json!({
                    "type": "event",
                    "event": "pr.checks_failed",
                    "filter": { "branches": ["main"], "labels": ["ci"] }
                }),
                NaraDisplayLang::Ko
            ),
            "이벤트 · pr.checks_failed (필터 2개)"
        );
    }

    #[test]
    fn draft_round_trips_event_filters_actions_and_guards_preserving_unknown_keys() {
        let base = AutomationRecord {
            id: "a-1".to_string(),
            name: "PR Watch".to_string(),
            description: Some("desc".to_string()),
            enabled: true,
            trigger: json!({
                "type": "event",
                "event": "pr.checks_failed",
                "futureTrigger": 1,
                "filter": { "branches": ["main"], "labels": ["ci"], "custom": ["x"] }
            }),
            action: json!({
                "type": "triage",
                "instructions": "check logs",
                "policy": { "comment": false, "autoStart": true, "labels": { "ready": ["r"] } }
            }),
            target: json!({ "projectId": "p-1" }),
            guards: json!({
                "overlapPolicy": "queue",
                "maxConcurrent": 2,
                "maxPerDay": 5,
                "quietHours": { "start": "22:00", "end": "07:00", "timezone": "UTC" },
                "catchUpMissed": true,
                "futureGuard": true
            }),
            ..Default::default()
        };
        let mut draft = AutomationDraft::of(&base);
        assert_eq!(draft.event, "pr.checks_failed");
        assert_eq!(draft.filter_branches, "main");
        assert_eq!(draft.filter_labels, "ci");
        assert_eq!(draft.action_kind, Some(ActionKind::Triage));
        assert_eq!(draft.instructions, "check logs");
        assert!(!draft.triage_comment);
        assert!(draft.triage_auto_start);
        assert_eq!(draft.overlap_policy, "queue");
        assert_eq!(draft.guard_max_concurrent, "2");
        assert_eq!(draft.guard_max_per_day, "5");
        assert!(draft.guard_quiet_enabled);
        assert!(draft.guard_catch_up_missed);

        assert_eq!(
            draft.edits(&base, true, NaraDisplayLang::Ko),
            UpdateAutomationRequest::default()
        );

        draft.filter_authors = "alice, bob".to_string();
        draft.triage_close_rejected = true;
        draft.guard_max_per_day = "8".to_string();
        let patch = draft.edits(&base, true, NaraDisplayLang::Ko);
        let trig = patch.trigger.unwrap();
        assert_eq!(trig["futureTrigger"], json!(1));
        assert_eq!(trig["filter"]["custom"], json!(["x"]));
        assert_eq!(trig["filter"]["authors"], json!(["alice", "bob"]));
        let act = patch.action.unwrap();
        assert_eq!(act["policy"]["labels"]["ready"], json!(["r"]));
        assert_eq!(act["policy"]["closeRejected"], json!(true));
        let guards = patch.guards.unwrap();
        assert_eq!(guards["futureGuard"], json!(true));
        assert_eq!(guards["maxPerDay"], json!(8));
        assert_eq!(guards["quietHours"]["timezone"], json!("UTC"));
    }

    #[test]
    fn draft_validation_blocks_invalid_triage_message_pm_and_guards() {
        let base_create = AutomationDraft {
            name: "Rule".to_string(),
            description: String::new(),
            enabled: true,
            kind: Some(TriggerKindFilter::Cron),
            cron: DEFAULT_CRON.to_string(),
            event: DEFAULT_AUTOMATION_EVENT.to_string(),
            filter_labels: String::new(),
            filter_authors: String::new(),
            filter_branches: String::new(),
            action_kind: Some(ActionKind::Triage),
            prompt: String::new(),
            message: String::new(),
            instructions: String::new(),
            triage_comment: true,
            triage_close_rejected: false,
            triage_auto_start: false,
            overlap_policy: "skip-if-running".to_string(),
            guard_max_concurrent: String::new(),
            guard_max_per_day: String::new(),
            guard_quiet_enabled: false,
            guard_quiet_start: DEFAULT_QUIET_START.to_string(),
            guard_quiet_end: DEFAULT_QUIET_END.to_string(),
            guard_catch_up_missed: false,
        };
        assert!(
            base_create
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );

        let mut manual_triage = base_create.clone();
        manual_triage.kind = Some(TriggerKindFilter::Manual);
        assert!(
            manual_triage
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );

        let mut msg_draft = base_create.clone();
        msg_draft.kind = Some(TriggerKindFilter::Event);
        msg_draft.action_kind = Some(ActionKind::MessagePm);
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );
        msg_draft.message = "ping pm".to_string();
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_ok()
        );

        let req = msg_draft.creation(json!({ "projectId": "p-1" }), true, NaraDisplayLang::Ko);
        assert_eq!(
            req.trigger,
            json!({ "type": "event", "event": "pr.checks_failed" })
        );
        assert_eq!(
            req.action,
            json!({ "type": "message_pm", "message": "ping pm" })
        );
        assert_eq!(req.guards, json!({}));

        msg_draft.guard_max_concurrent = "0".to_string();
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );
        msg_draft.guard_max_concurrent = "2".to_string();
        msg_draft.guard_max_per_day = "0".to_string();
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );
        msg_draft.guard_max_per_day = "5".to_string();
        msg_draft.guard_quiet_enabled = true;
        msg_draft.guard_quiet_start = "bad".to_string();
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_err()
        );
        msg_draft.guard_quiet_start = "23:00".to_string();
        assert!(
            msg_draft
                .validate_for_save(None, true, NaraDisplayLang::Ko)
                .is_ok()
        );
    }

    #[test]
    fn extended_guards_capability_gate_fails_closed() {
        let mut caps = Capabilities {
            schema: 1,
            items: std::collections::BTreeMap::new(),
            ..Default::default()
        };
        assert!(!extended_guards_allowed(None));
        assert!(!extended_guards_allowed(Some(&caps)));
        caps.items.insert(
            CapabilityId::AutomationsExtendedGuards.id().to_string(),
            desk_protocol::CapabilityState::Available,
        );
        assert!(extended_guards_allowed(Some(&caps)));
    }

    #[test]
    fn draft_rebase_detects_conflicts_in_filters_and_guards() {
        let base = AutomationRecord {
            id: "a-2".to_string(),
            name: "Rebase".to_string(),
            trigger: json!({
                "type": "event",
                "event": "pr.opened",
                "filter": { "branches": ["main"] }
            }),
            action: json!({ "type": "message_pm", "message": "hi" }),
            guards: json!({ "overlapPolicy": "skip-if-running", "maxConcurrent": 1 }),
            ..Default::default()
        };
        let mut latest = base.clone();
        latest.trigger["filter"]["branches"] = json!(["develop"]);
        latest.guards["maxConcurrent"] = json!(4);

        let mut mine = AutomationDraft::of(&base);
        mine.filter_branches = "release".to_string();
        mine.guard_max_concurrent = "2".to_string();
        let (_, clashes) = mine.rebase(&base, &latest, true, NaraDisplayLang::Ko);
        assert!(clashes.contains(&"조건"));
        assert!(clashes.contains(&"보호 설정"));
    }

    #[test]
    fn rebase_preserves_remote_action_kind_and_merges_triage_and_guards_per_field() {
        let base_session = AutomationRecord {
            id: "a-kind".to_string(),
            name: "before".to_string(),
            trigger: json!({ "type": "cron", "expression": "0 9 * * 1" }),
            action: json!({ "type": "start_session", "prompt": "ask" }),
            guards: json!({}),
            ..Default::default()
        };
        let mut remote_triage = base_session.clone();
        remote_triage.action = json!({ "type": "triage", "instructions": "theirs" });

        let mut mine = AutomationDraft::of(&base_session);
        mine.name = "after".to_string();
        mine.prompt = "mine".to_string();
        let (rebased, clashes) =
            mine.rebase(&base_session, &remote_triage, true, NaraDisplayLang::Ko);
        assert_eq!(clashes, vec![ACTION_KIND]);
        assert_eq!(rebased.action_kind, Some(ActionKind::Triage));
        assert_eq!(rebased.instructions, "theirs");
        assert_eq!(rebased.prompt, "mine");
        let second_edits = rebased.edits(&remote_triage, true, NaraDisplayLang::Ko);
        assert_eq!(second_edits.name.as_deref(), Some("after"));
        assert!(second_edits.action.is_none());

        let mut user_switched = AutomationDraft::of(&base_session);
        user_switched.action_kind = Some(ActionKind::MessagePm);
        user_switched.message = "hi".to_string();
        let (_, switch_clashes) =
            user_switched.rebase(&base_session, &remote_triage, true, NaraDisplayLang::Ko);
        assert_eq!(switch_clashes, vec!["동작"]);

        let mut remote_prompt_kind = base_session.clone();
        remote_prompt_kind.action = json!({ "type": "prompt", "prompt": "ask" });
        let mut mine_prompt = AutomationDraft::of(&base_session);
        mine_prompt.prompt = "updated".to_string();
        let (merged_kind, kind_clashes) = mine_prompt.rebase(
            &base_session,
            &remote_prompt_kind,
            true,
            NaraDisplayLang::Ko,
        );
        assert!(kind_clashes.is_empty());
        assert_eq!(merged_kind.action_kind, Some(ActionKind::Prompt));
        assert_eq!(merged_kind.prompt, "updated");

        let base_triage = AutomationRecord {
            id: "a-triage".to_string(),
            name: "Triage".to_string(),
            trigger: json!({ "type": "event", "event": "issue.opened" }),
            action: json!({
                "type": "triage",
                "instructions": "old",
                "policy": { "comment": true, "closeRejected": false, "autoStart": false }
            }),
            guards: json!({
                "overlapPolicy": "skip-if-running",
                "maxConcurrent": 1,
                "maxPerDay": 5,
                "quietHours": null,
                "catchUpMissed": false
            }),
            ..Default::default()
        };
        let mut remote_fields = base_triage.clone();
        remote_fields.action["instructions"] = json!("remote instructions");
        remote_fields.action["policy"]["autoStart"] = json!(true);
        remote_fields.guards["maxConcurrent"] = json!(3);
        remote_fields.guards["maxPerDay"] = json!(10);
        remote_fields.guards["quietHours"] = json!({ "start": "01:00", "end": "05:00" });
        remote_fields.guards["catchUpMissed"] = json!(true);

        let mut local_fields = AutomationDraft::of(&base_triage);
        local_fields.triage_comment = false;
        local_fields.overlap_policy = "queue".to_string();
        let (merged, merged_clashes) =
            local_fields.rebase(&base_triage, &remote_fields, true, NaraDisplayLang::Ko);
        assert!(merged_clashes.is_empty());
        assert!(!merged.triage_comment);
        assert!(merged.triage_auto_start);
        assert_eq!(merged.instructions, "remote instructions");
        assert_eq!(merged.overlap_policy, "queue");
        assert_eq!(merged.guard_max_concurrent, "3");
        assert_eq!(merged.guard_max_per_day, "10");
        assert!(merged.guard_quiet_enabled);
        assert_eq!(merged.guard_quiet_start, "01:00");
        assert_eq!(merged.guard_quiet_end, "05:00");
        assert!(merged.guard_catch_up_missed);

        let patch = merged.edits(&remote_fields, true, NaraDisplayLang::Ko);
        let act = patch.action.unwrap();
        assert_eq!(act["instructions"], json!("remote instructions"));
        assert_eq!(act["policy"]["comment"], json!(false));
        assert_eq!(act["policy"]["autoStart"], json!(true));
        let guards = patch.guards.unwrap();
        assert_eq!(guards["overlapPolicy"], json!("queue"));
        assert_eq!(guards["maxConcurrent"], json!(3));
        assert_eq!(guards["maxPerDay"], json!(10));
        assert_eq!(guards["quietHours"]["start"], json!("01:00"));
        assert_eq!(guards["catchUpMissed"], json!(true));
    }

    #[test]
    fn r3_second_saves_after_action_kind_conflicts_and_post_rebase_triage_guard() {
        let base_session = AutomationRecord {
            id: "r3-1".to_string(),
            name: "before".to_string(),
            trigger: json!({ "type": "event", "event": "issue.opened" }),
            action: json!({ "type": "start_session", "prompt": "ask" }),
            guards: json!({}),
            ..Default::default()
        };
        let mut remote_triage = base_session.clone();
        remote_triage.action = json!({
            "type": "triage",
            "instructions": "theirs",
            "policy": { "comment": true, "closeRejected": false, "autoStart": false }
        });

        let mut mine = AutomationDraft::of(&base_session);
        mine.prompt = "mine".to_string();
        let (mut after_clash, clashes) =
            mine.rebase(&base_session, &remote_triage, true, NaraDisplayLang::Ko);
        assert_eq!(clashes, vec![ACTION_KIND]);
        assert_eq!(after_clash.action_kind, Some(ActionKind::Triage));
        assert_eq!(after_clash.prompt, "mine");

        after_clash.instructions = "my triage".to_string();
        after_clash.triage_auto_start = true;
        let (second_merged, second_clashes) =
            after_clash.rebase(&remote_triage, &remote_triage, true, NaraDisplayLang::Ko);
        assert!(second_clashes.is_empty());
        assert_eq!(second_merged.instructions, "my triage");
        assert!(second_merged.triage_auto_start);
        let second_patch = second_merged.edits(&remote_triage, true, NaraDisplayLang::Ko);
        let act = second_patch.action.unwrap();
        assert_eq!(act["instructions"], json!("my triage"));
        assert_eq!(act["policy"]["autoStart"], json!(true));

        let base_msg = AutomationRecord {
            id: "r3-2".to_string(),
            name: "msg".to_string(),
            trigger: json!({ "type": "event", "event": "pr.opened" }),
            action: json!({ "type": "message_pm", "message": "old" }),
            guards: json!({}),
            ..Default::default()
        };
        let mut remote_session = base_msg.clone();
        remote_session.action = json!({ "type": "start_session", "prompt": "remote" });
        let mut mine_msg = AutomationDraft::of(&base_msg);
        mine_msg.name = "msg-2".to_string();
        mine_msg.message = "new msg".to_string();
        let (msg_after_clash, msg_clashes) =
            mine_msg.rebase(&base_msg, &remote_session, true, NaraDisplayLang::Ko);
        assert_eq!(msg_clashes, vec![ACTION_KIND]);
        assert_eq!(msg_after_clash.action_kind, Some(ActionKind::StartSession));
        let (msg_second, msg_second_clashes) =
            msg_after_clash.rebase(&remote_session, &remote_session, true, NaraDisplayLang::Ko);
        assert!(msg_second_clashes.is_empty());
        assert!(
            msg_second
                .edits(&remote_session, true, NaraDisplayLang::Ko)
                .action
                .is_none()
        );
        assert_eq!(
            msg_second
                .edits(&remote_session, true, NaraDisplayLang::Ko)
                .name
                .as_deref(),
            Some("msg-2")
        );

        let base_triage = AutomationRecord {
            id: "r3-3".to_string(),
            name: "tri".to_string(),
            trigger: json!({ "type": "event", "event": "issue.opened" }),
            action: json!({
                "type": "triage",
                "instructions": "old",
                "policy": { "comment": true, "closeRejected": false, "autoStart": false }
            }),
            guards: json!({}),
            ..Default::default()
        };
        let mut remote_sess_from_triage = base_triage.clone();
        remote_sess_from_triage.action = json!({ "type": "start_session", "prompt": "remote" });
        let mut mine_triage = AutomationDraft::of(&base_triage);
        mine_triage.name = "tri-2".to_string();
        mine_triage.instructions = "edited".to_string();
        mine_triage.triage_auto_start = true;
        let (tri_after_clash, tri_clashes) = mine_triage.rebase(
            &base_triage,
            &remote_sess_from_triage,
            true,
            NaraDisplayLang::Ko,
        );
        assert_eq!(tri_clashes, vec![ACTION_KIND]);
        assert_eq!(tri_after_clash.action_kind, Some(ActionKind::StartSession));
        let (tri_second, tri_second_clashes) = tri_after_clash.rebase(
            &remote_sess_from_triage,
            &remote_sess_from_triage,
            true,
            NaraDisplayLang::Ko,
        );
        assert!(tri_second_clashes.is_empty());
        assert!(
            tri_second
                .edits(&remote_sess_from_triage, true, NaraDisplayLang::Ko)
                .action
                .is_none()
        );
        assert_eq!(
            tri_second
                .edits(&remote_sess_from_triage, true, NaraDisplayLang::Ko)
                .name
                .as_deref(),
            Some("tri-2")
        );

        let mut round_trip = AutomationDraft::of(&base_session);
        round_trip.name = "renamed".to_string();
        round_trip.triage_auto_start = true;
        let (rt_merged, rt_clashes) =
            round_trip.rebase(&base_session, &base_session, true, NaraDisplayLang::Ko);
        assert!(rt_clashes.is_empty());
        assert!(
            rt_merged
                .edits(&base_session, true, NaraDisplayLang::Ko)
                .action
                .is_none()
        );
        assert_eq!(
            rt_merged
                .edits(&base_session, true, NaraDisplayLang::Ko)
                .name
                .as_deref(),
            Some("renamed")
        );

        let mut remote_manual = base_session.clone();
        remote_manual.trigger = json!({ "type": "manual" });
        let mut user_triage = AutomationDraft::of(&base_session);
        user_triage.action_kind = Some(ActionKind::Triage);
        let (invalid_merged, invalid_clashes) =
            user_triage.rebase(&base_session, &remote_manual, true, NaraDisplayLang::Ko);
        assert!(invalid_clashes.is_empty());
        assert!(
            post_rebase_invalid_triage(&invalid_merged, &remote_manual, NaraDisplayLang::Ko)
                .is_some()
        );

        let mut legacy_triage_cron = base_triage.clone();
        legacy_triage_cron.trigger = json!({ "type": "cron", "expression": "0 9 * * 1" });
        let mut legacy_rename = AutomationDraft::of(&legacy_triage_cron);
        legacy_rename.name = "legacy-renamed".to_string();
        assert!(
            post_rebase_invalid_triage(&legacy_rename, &legacy_triage_cron, NaraDisplayLang::Ko)
                .is_none()
        );

        let mut zero_day_record = base_session.clone();
        zero_day_record.guards = json!({ "overlapPolicy": "skip-if-running", "maxPerDay": 0 });
        let mut overlap_only = AutomationDraft::of(&zero_day_record);
        overlap_only.overlap_policy = "queue".to_string();
        assert!(
            overlap_only
                .validate_for_save(Some(&zero_day_record), false, NaraDisplayLang::Ko)
                .is_ok()
        );
        assert!(
            overlap_only
                .validate_for_save(Some(&zero_day_record), true, NaraDisplayLang::Ko)
                .is_err()
        );
    }
}
