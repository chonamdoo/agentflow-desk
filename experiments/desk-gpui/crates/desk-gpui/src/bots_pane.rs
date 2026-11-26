use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, UniformListScrollHandle, Window, actions, div, prelude::*, px, rgb, rgba, size,
    uniform_list,
};

use crate::composer::ComposerBuffer;
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, panel_border,
    primary_action_style, status_badge, status_pill,
};

actions!(bots_pane, [BotsComposerPaste]);

const MAX_WALKTHROUGH_VISIBLE_NODES: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotListItemView {
    pub bot_id: String,
    pub name: String,
    pub role: String,
    pub origin_template_id: Option<String>,
    pub state: String,
    pub autonomy_level: u8,
    pub exec_tier: u8,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotRunItemView {
    pub run_id: String,
    pub state: String,
    pub prompt: String,
    pub summary: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotWalkthroughNodeView {
    pub node_id: String,
    pub label: String,
    pub kind: String,
    pub summary: String,
    pub file_paths: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotWalkthroughView {
    pub total_node_count: usize,
    pub nodes: Vec<BotWalkthroughNodeView>,
}

#[derive(Clone)]
pub struct BotsPaneCallbacks {
    pub on_select_bot: Arc<dyn Fn(String) + Send + Sync>,
    pub on_run_prompt: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_toggle_state: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_toggle_estop: Arc<dyn Fn(bool) + Send + Sync>,
    pub on_refresh: Arc<dyn Fn() + Send + Sync>,
    pub on_open_web_bots: Arc<dyn Fn() + Send + Sync>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltinPackCopy {
    pub pack_id: &'static str,
    pub canonical_role: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub starters: [&'static str; 2],
}

const BUILTIN_PACKS: [BuiltinPackCopy; 8] = [
    BuiltinPackCopy {
        pack_id: "research_watch",
        canonical_role: "research_watch",
        title: "자료 조사·모니터링 봇",
        summary: "허용된 피드와 문서의 변화를 LLM 호출 없이 감지하고, 출처를 밝힌 조사 보고서를 작성합니다.",
        starters: [
            "등록된 피드에서 최근 바뀐 내용을 출처와 함께 요약해 주세요.",
            "최근 변경 사항을 정리한 조사 보고서 초안을 만들고, 확인되지 않은 항목을 따로 표시해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "content_studio",
        canonical_role: "content",
        title: "콘텐츠 스튜디오 봇",
        summary: "정해진 플랫폼 규칙에 맞춰 멀티 슬라이드 카드뉴스, PDF 발표 자료, 소셜 초안을 만듭니다. 모든 결과물은 사람의 검수 승인을 거쳐야 합니다.",
        starters: [
            "새 기능 안내용 5장 카드뉴스 구성안과 본문 초안을 만들어 주세요.",
            "검수용 PDF 발표 자료 초안을 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "inbox_triage",
        canonical_role: "inbox_calendar_draft",
        title: "받은편지함·일정 초안 봇",
        summary: "확인된 메일 스레드를 읽고 사람이 검토할 회신 초안만 작성합니다. 외부 전송 권한이 없어 메일을 직접 보낼 수 없습니다.",
        starters: [
            "읽지 않은 스레드를 긴급도순으로 정리하고 답장이 필요한 항목을 알려 주세요.",
            "오늘 우선 처리할 메일의 회신 초안을 작성해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "ops_incident",
        canonical_role: "ops_incident",
        title: "운영·장애 분류 봇",
        summary: "알림 로그와 운영 문서를 대조해 장애 보고서를 작성하고, 코드 수정은 코딩 조정 봇을 거쳐 af에 위임합니다.",
        starters: [
            "최근 알림 로그를 시간순으로 정리해 장애 원인과 근거를 요약해 주세요.",
            "장애 보고서 초안을 작성하고 af에 넘길 코드 수정 요청서를 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "data_analyst",
        canonical_role: "data_analysis",
        title: "데이터 분석 봇",
        summary: "격리된 SQLite 환경에서 표 데이터를 분석하고, 합계를 대조한 CSV 파일과 Bot Page 보고서를 만듭니다.",
        starters: [
            "SQLite에서 최근 CSV 데이터의 일별 합계와 누락 항목을 대조해 주세요.",
            "최근 내보낸 데이터로 주요 지표 요약과 Bot Page 초안을 만들어 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "coding_coordinator",
        canonical_role: "coding",
        title: "코딩 조정 봇",
        summary: "저장소를 읽기 전용으로 살펴보고, 직접 git을 수정하지 않은 채 코딩 작업을 af에 위임합니다. 완료는 검증된 run.done 영수증이 확인될 때만 인정합니다.",
        starters: [
            "저장소를 읽기 전용으로 점검하고 af에 위임할 작업 요약과 수락 기준을 작성해 주세요.",
            "열린 PR과 CI 상태를 확인하고 run.done 이벤트가 기록된 작업만 정리해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "tinkerbot",
        canonical_role: "tool_builder",
        title: "TinkerBot (HTTP 도구 명세 작성)",
        summary: "선언형 HTTP 도구 명세 초안을 작성합니다. 생성된 결과물은 사람이 직접 검수해 승인하기 전까지 실행되지 않는 비활성 상태로 유지됩니다.",
        starters: [
            "공개 HTTPS API를 조회하는 읽기 전용 HTTP 도구 명세 초안을 작성해 주세요.",
            "제안된 HTTP 도구 명세의 입력·출력 스키마와 필요한 시크릿 항목을 점검해 주세요.",
        ],
    },
    BuiltinPackCopy {
        pack_id: "eggbot",
        canonical_role: "ops_doctor",
        title: "Dr. Eggbot (0-LLM 루틴 진단)",
        summary: "LLM 호출 0회로 사용량과 루틴 실행 기록을 진단합니다. 사전 확인 추가, SQLite 분리, 실행 주기 조정처럼 토큰을 아낄 개선안을 제안합니다.",
        starters: [
            "LLM 호출 0회로 루틴 실행 기록을 점검하고 불필요한 반복 호출을 찾아 주세요.",
            "최근 토큰 사용량과 큰 CSV 처리 기록을 분석해 절감 방안을 정리해 주세요.",
        ],
    },
];

const FALLBACK_ALIASES: [(&str, &str); 17] = [
    ("research & watch bot", "research_watch"),
    ("자료 조사·모니터링 봇", "research_watch"),
    ("content studio bot", "content_studio"),
    ("콘텐츠 스튜디오 봇", "content_studio"),
    ("inbox & calendar read-and-draft bot", "inbox_triage"),
    ("받은편지함·일정 초안 봇", "inbox_triage"),
    ("받은함·일정 초안 봇", "inbox_triage"),
    ("ops & incident triage bot", "ops_incident"),
    ("운영·장애 분류 봇", "ops_incident"),
    ("data analyst bot", "data_analyst"),
    ("데이터 분석 봇", "data_analyst"),
    ("coding coordinator bot", "coding_coordinator"),
    ("코딩 조정 봇", "coding_coordinator"),
    ("tinkerbot (inert tool spec builder)", "tinkerbot"),
    ("tinkerbot (http 도구 명세 작성)", "tinkerbot"),
    ("dr. eggbot (0-llm routine doctor)", "eggbot"),
    ("dr. eggbot (0-llm 루틴 진단)", "eggbot"),
];

fn normalize_identifier(raw: &str) -> String {
    raw.trim().to_lowercase().replace('-', "_")
}

fn find_builtin_pack_by_id(raw: &str) -> Option<&'static BuiltinPackCopy> {
    let normalized = normalize_identifier(raw);
    if normalized.is_empty() {
        return None;
    }
    BUILTIN_PACKS.iter().find(|pack| pack.pack_id == normalized)
}

fn find_builtin_pack_by_alias(raw: &str) -> Option<&'static BuiltinPackCopy> {
    let normalized = raw.trim().to_lowercase();
    if normalized.is_empty() {
        return None;
    }
    if let Some(direct) = find_builtin_pack_by_id(&normalized) {
        return Some(direct);
    }
    FALLBACK_ALIASES
        .iter()
        .find(|(alias, _)| *alias == normalized)
        .and_then(|(_, pack_id)| find_builtin_pack_by_id(pack_id))
}

pub fn resolve_builtin_pack_copy(bot: &BotListItemView) -> Option<&'static BuiltinPackCopy> {
    if let Some(origin) = bot.origin_template_id.as_deref() {
        let trimmed = origin.trim();
        if !trimmed.is_empty() {
            return find_builtin_pack_by_id(trimmed);
        }
    }

    let candidate = find_builtin_pack_by_alias(&bot.name)?;
    let normalized_role = normalize_identifier(&bot.role);
    if normalized_role == candidate.canonical_role {
        Some(candidate)
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WalkthroughStageSummary {
    pub kind: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub tone: StatusTone,
    pub count: usize,
}

const PIPELINE_STAGES: [(&str, &str, &str, StatusTone); 5] = [
    ("entry", "본체", "봇 지침(SOUL)", StatusTone::Running),
    ("guard", "가드", "권한 탭에서 설정", StatusTone::Failed),
    ("module", "실행", "작업 실행 시 생성", StatusTone::Done),
    ("store", "산출물", "완료 산출물·증거", StatusTone::Sealed),
    ("ui", "페이지", "생성된 결과 페이지", StatusTone::Needs),
];

pub fn summarize_walkthrough_stages(
    graph: Option<&BotWalkthroughView>,
) -> [WalkthroughStageSummary; 5] {
    let mut counts = [0usize; 5];
    if let Some(view) = graph {
        for node in &view.nodes {
            let kind = node.kind.trim().to_ascii_lowercase();
            for (idx, (stage_kind, _, _, _)) in PIPELINE_STAGES.iter().enumerate() {
                if kind == *stage_kind {
                    counts[idx] += 1;
                    break;
                }
            }
        }
    }
    std::array::from_fn(|idx| {
        let (kind, label, hint, tone) = PIPELINE_STAGES[idx];
        WalkthroughStageSummary {
            kind,
            label,
            hint,
            tone,
            count: counts[idx],
        }
    })
}

fn walkthrough_kind_label(kind: &str) -> &'static str {
    match kind.trim().to_ascii_lowercase().as_str() {
        "entry" => "본체",
        "guard" => "가드",
        "module" => "실행",
        "store" => "산출물",
        "ui" => "페이지",
        "test" => "검증",
        _ => "노드",
    }
}

fn walkthrough_kind_tone(kind: &str) -> StatusTone {
    match kind.trim().to_ascii_lowercase().as_str() {
        "entry" => StatusTone::Running,
        "guard" => StatusTone::Failed,
        "module" => StatusTone::Done,
        "store" => StatusTone::Sealed,
        "ui" => StatusTone::Needs,
        _ => StatusTone::Idle,
    }
}

fn is_walkthrough_human_gate(kind: &str) -> bool {
    matches!(kind.trim().to_ascii_lowercase().as_str(), "guard" | "ui")
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct StarterAutoFillState {
    auto_filled: Option<(String, String)>,
    dirty_bot_id: Option<String>,
    prev_bot_id: Option<String>,
}

impl StarterAutoFillState {
    fn sync(
        &mut self,
        composer: &mut ComposerBuffer,
        active_bot: Option<&BotListItemView>,
        runs_len: usize,
        estop_active: bool,
    ) {
        let Some(bot) = active_bot else {
            if let Some((_, val)) = &self.auto_filled
                && composer.text() == val
            {
                composer.clear();
                self.auto_filled = None;
            }
            self.prev_bot_id = None;
            return;
        };

        let active_bot_id = bot.bot_id.as_str();
        if self.prev_bot_id.as_deref() != Some(active_bot_id) {
            self.prev_bot_id = Some(active_bot_id.to_string());
            self.dirty_bot_id = None;
        }

        let current_text = composer.text().to_string();
        let matches_untouched = matches!(
            &self.auto_filled,
            Some((id, val)) if id == active_bot_id && val == &current_text
        );
        let is_prev_on_switch = matches!(
            &self.auto_filled,
            Some((id, val)) if id != active_bot_id && val == &current_text
        );

        let first_starter = resolve_builtin_pack_copy(bot).map(|copy| copy.starters[0]);
        let is_paused = is_bot_paused(bot);
        let can_auto_fill = !estop_active && !is_paused && runs_len == 0 && first_starter.is_some();

        if !can_auto_fill {
            if matches_untouched || is_prev_on_switch {
                composer.clear();
                self.auto_filled = None;
            }
            return;
        }

        if self.dirty_bot_id.as_deref() == Some(active_bot_id) {
            return;
        }

        if let Some(starter) = first_starter
            && (current_text.is_empty() || matches_untouched || is_prev_on_switch)
        {
            if current_text != starter {
                set_composer_text(composer, starter);
            }
            self.auto_filled = Some((active_bot_id.to_string(), starter.to_string()));
        }
    }

    fn mark_manual_edit(&mut self, active_bot_id: Option<&str>) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
    }

    fn clear_prompt(&mut self, composer: &mut ComposerBuffer, active_bot_id: Option<&str>) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
        composer.clear();
    }

    fn pick_starter(
        &mut self,
        composer: &mut ComposerBuffer,
        active_bot_id: Option<&str>,
        starter: &str,
    ) {
        self.dirty_bot_id = active_bot_id.map(str::to_string);
        self.auto_filled = None;
        set_composer_text(composer, starter);
    }
}

fn set_composer_text(composer: &mut ComposerBuffer, value: &str) {
    composer.clear();
    if !value.is_empty() {
        composer.replace_text_in_range(None, value);
    }
}

fn is_bot_paused(bot: &BotListItemView) -> bool {
    matches!(
        bot.state.trim().to_ascii_lowercase().as_str(),
        "paused" | "estopped" | "archived"
    )
}

fn is_bot_estopped(bot: &BotListItemView) -> bool {
    bot.state.trim().eq_ignore_ascii_case("estopped")
}

fn is_bot_archived(bot: &BotListItemView) -> bool {
    bot.state.trim().eq_ignore_ascii_case("archived")
}

fn display_bot_title(bot: &BotListItemView) -> &str {
    resolve_builtin_pack_copy(bot)
        .map(|copy| copy.title)
        .unwrap_or(bot.name.as_str())
}

fn autonomy_badge_label(level: u8, exec_tier: u8) -> String {
    let level_text = match level {
        0 => "관찰",
        1 => "승인",
        2 => "반자동",
        _ => "자율",
    };
    format!("L{level} {level_text} · T{exec_tier}")
}

fn badge_for_bot_state(state: &str) -> StatusBadgeSpec {
    match state.trim().to_ascii_lowercase().as_str() {
        "active" => StatusBadgeSpec {
            glyph: "●",
            label: "활성",
            tone: StatusTone::Done,
        },
        "paused" => StatusBadgeSpec {
            glyph: "⏸",
            label: "일시정지",
            tone: StatusTone::Refusal,
        },
        "estopped" => StatusBadgeSpec {
            glyph: "⊘",
            label: "E-STOP",
            tone: StatusTone::Failed,
        },
        "archived" => StatusBadgeSpec {
            glyph: "▣",
            label: "보관됨",
            tone: StatusTone::Refusal,
        },
        "error" | "failed" => StatusBadgeSpec {
            glyph: "⊘",
            label: "오류",
            tone: StatusTone::Failed,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "대기",
            tone: StatusTone::Idle,
        },
    }
}

fn badge_for_run_state(state: &str) -> StatusBadgeSpec {
    match state.trim().to_ascii_lowercase().as_str() {
        "done" | "completed" | "succeeded" => StatusBadgeSpec {
            glyph: "✓",
            label: "완료",
            tone: StatusTone::Done,
        },
        "quiet_skip" => StatusBadgeSpec {
            glyph: "○",
            label: "변경 없음",
            tone: StatusTone::Idle,
        },
        "running" | "working" | "active" | "precheck" | "verifying" => StatusBadgeSpec {
            glyph: "◐",
            label: "실행 중",
            tone: StatusTone::Running,
        },
        "estopped" => StatusBadgeSpec {
            glyph: "⊘",
            label: "E-STOP",
            tone: StatusTone::Failed,
        },
        "failed" | "error" | "blocked" => StatusBadgeSpec {
            glyph: "⊘",
            label: "실패",
            tone: StatusTone::Failed,
        },
        "waiting" | "queued" | "needs_you" | "pending" | "waiting_approval"
        | "waiting_human_wall" | "waiting_delegation" | "awaiting_signoff" => StatusBadgeSpec {
            glyph: "◉",
            label: "대기 중",
            tone: StatusTone::Needs,
        },
        "cancelled" | "aborted" => StatusBadgeSpec {
            glyph: "✕",
            label: "취소됨",
            tone: StatusTone::Refusal,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "기록",
            tone: StatusTone::Idle,
        },
    }
}

fn format_run_timestamp(created_at: i64) -> String {
    if created_at <= 0 {
        return "-".to_string();
    }
    let secs = if created_at > 10_000_000_000 {
        created_at / 1000
    } else {
        created_at
    };
    let day_secs = secs.rem_euclid(86_400);
    let hours = day_secs / 3_600;
    let minutes = (day_secs % 3_600) / 60;
    let seconds = day_secs % 60;
    format!("{hours:02}:{minutes:02}:{seconds:02} UTC")
}

pub struct BotsPane {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    bots: Vec<BotListItemView>,
    selected_bot_id: Option<String>,
    runs_by_bot: HashMap<String, Vec<BotRunItemView>>,
    walkthrough_by_bot: HashMap<String, BotWalkthroughView>,
    selected_run_id: Option<String>,
    selected_node_id: Option<String>,
    walkthrough_expanded: bool,
    estop_active: bool,
    busy: bool,
    error_message: Option<String>,
    composer: ComposerBuffer,
    auto_fill: StarterAutoFillState,
    bots_scroll: UniformListScrollHandle,
    runs_scroll: UniformListScrollHandle,
    composer_bounds: Option<Bounds<Pixels>>,
    composer_caret_x: Option<Pixels>,
    callbacks: BotsPaneCallbacks,
}

impl BotsPane {
    pub fn new(cx: &mut Context<Self>, callbacks: BotsPaneCallbacks) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            bots: Vec::new(),
            selected_bot_id: None,
            runs_by_bot: HashMap::new(),
            walkthrough_by_bot: HashMap::new(),
            selected_run_id: None,
            selected_node_id: None,
            walkthrough_expanded: false,
            estop_active: false,
            busy: false,
            error_message: None,
            composer: ComposerBuffer::new(),
            auto_fill: StarterAutoFillState::default(),
            bots_scroll: UniformListScrollHandle::new(),
            runs_scroll: UniformListScrollHandle::new(),
            composer_bounds: None,
            composer_caret_x: None,
            callbacks,
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        cx.notify();
    }

    pub fn set_bots(
        &mut self,
        bots: Vec<BotListItemView>,
        selected_bot_id: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let prev_selected = self.selected_bot_id.clone();
        let next_selected = selected_bot_id
            .filter(|id| bots.iter().any(|b| &b.bot_id == id))
            .or_else(|| {
                self.selected_bot_id
                    .as_ref()
                    .filter(|id| bots.iter().any(|b| &b.bot_id == *id))
                    .cloned()
            })
            .or_else(|| bots.iter().find(|b| b.is_primary).map(|b| b.bot_id.clone()))
            .or_else(|| bots.first().map(|b| b.bot_id.clone()));

        self.bots = bots;
        self.selected_bot_id = next_selected;

        if prev_selected != self.selected_bot_id {
            self.selected_run_id = None;
            self.selected_node_id = None;
            self.sync_walkthrough_expansion();
        }
        self.sync_auto_fill();
        cx.notify();
    }

    pub fn set_runs(&mut self, bot_id: &str, runs: Vec<BotRunItemView>, cx: &mut Context<Self>) {
        self.runs_by_bot.insert(bot_id.to_string(), runs);
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            if let Some(sel) = &self.selected_run_id
                && !self
                    .runs_by_bot
                    .get(bot_id)
                    .is_some_and(|list| list.iter().any(|r| &r.run_id == sel))
            {
                self.selected_run_id = None;
            }
            self.sync_auto_fill();
        }
        cx.notify();
    }

    pub fn set_walkthrough(
        &mut self,
        bot_id: &str,
        graph: Option<BotWalkthroughView>,
        cx: &mut Context<Self>,
    ) {
        match graph {
            Some(view) => {
                self.walkthrough_by_bot.insert(bot_id.to_string(), view);
            }
            None => {
                self.walkthrough_by_bot.remove(bot_id);
            }
        }
        if self.selected_bot_id.as_deref() == Some(bot_id) {
            if let Some(sel) = &self.selected_node_id
                && !self
                    .walkthrough_by_bot
                    .get(bot_id)
                    .is_some_and(|g| g.nodes.iter().any(|n| &n.node_id == sel))
            {
                self.selected_node_id = None;
            }
            self.sync_walkthrough_expansion();
        }
        cx.notify();
    }

    pub fn set_estop(&mut self, active: bool, cx: &mut Context<Self>) {
        self.estop_active = active;
        self.sync_auto_fill();
        cx.notify();
    }

    pub fn set_busy(&mut self, busy: bool, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.error_message = error;
        cx.notify();
    }

    pub fn focus_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub fn handle_paste(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let active_id = self.selected_bot_id.clone();
            self.auto_fill.mark_manual_edit(active_id.as_deref());
            self.composer.replace_text_in_range(None, &text);
            cx.notify();
        }
    }

    fn active_bot(&self) -> Option<&BotListItemView> {
        let id = self.selected_bot_id.as_deref()?;
        self.bots.iter().find(|b| b.bot_id == id)
    }

    fn active_runs(&self) -> &[BotRunItemView] {
        self.selected_bot_id
            .as_deref()
            .and_then(|id| self.runs_by_bot.get(id))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn active_walkthrough(&self) -> Option<&BotWalkthroughView> {
        self.selected_bot_id
            .as_deref()
            .and_then(|id| self.walkthrough_by_bot.get(id))
    }

    fn is_input_disabled(&self) -> bool {
        let Some(bot) = self.active_bot() else {
            return true;
        };
        self.estop_active || self.busy || is_bot_paused(bot)
    }

    fn sync_auto_fill(&mut self) {
        let active_bot = self.active_bot().cloned();
        let runs_len = self.active_runs().len();
        self.auto_fill.sync(
            &mut self.composer,
            active_bot.as_ref(),
            runs_len,
            self.estop_active,
        );
    }

    fn sync_walkthrough_expansion(&mut self) {
        let total = self
            .active_walkthrough()
            .map(|g| g.total_node_count)
            .unwrap_or(0);
        self.walkthrough_expanded = total > 1 || self.selected_node_id.is_some();
    }

    fn select_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if self.selected_bot_id.as_deref() == Some(bot_id.as_str()) {
            return;
        }
        self.selected_bot_id = Some(bot_id.clone());
        self.selected_run_id = None;
        self.selected_node_id = None;
        self.sync_walkthrough_expansion();
        self.sync_auto_fill();
        (self.callbacks.on_select_bot)(bot_id);
        cx.notify();
    }

    fn clear_prompt(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill
            .clear_prompt(&mut self.composer, active_id.as_deref());
        cx.notify();
    }

    fn pick_starter(&mut self, starter: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill
            .pick_starter(&mut self.composer, active_id.as_deref(), starter);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn trigger_submit(&mut self, cx: &mut Context<Self>) {
        if self.is_input_disabled() || self.composer.is_composing() {
            return;
        }
        let Some(bot_id) = self.selected_bot_id.clone() else {
            return;
        };
        let Some(raw) = self.composer.take_for_send() else {
            return;
        };
        let trimmed = raw.trim().to_string();
        if trimmed.is_empty() {
            return;
        }
        self.auto_fill.mark_manual_edit(Some(&bot_id));
        self.error_message = None;
        (self.callbacks.on_run_prompt)(bot_id, trimmed);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text and Korean IME composition flow exclusively via GPUI EntityInputHandler.
        let ks = &event.keystroke;
        if ks.modifiers.platform || self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        match ks.key.as_str() {
            "enter" => {
                if self.composer.is_composing() {
                    return;
                }
                if ks.modifiers.shift {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    self.composer.insert_newline();
                } else {
                    self.trigger_submit(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.composer.backspace() {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.composer.delete() {
                    self.auto_fill.mark_manual_edit(active_id.as_deref());
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.composer.is_composing() {
                    return;
                }
                self.composer.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for BotsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for BotsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.composer.text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        self.composer.replace_text_in_range(range_utf16, text);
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
        if self.is_input_disabled() {
            return;
        }
        let active_id = self.selected_bot_id.clone();
        self.auto_fill.mark_manual_edit(active_id.as_deref());
        self.composer
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.composer_bounds.unwrap_or(element_bounds);
        let x = self
            .composer_caret_x
            .unwrap_or_else(|| base.left() + px(10.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(11.0)),
            size(px(12.0), px(20.0)),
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

struct BotsComposerInputHook {
    pane: Entity<BotsPane>,
    palette: &'static ThemePalette,
    text: String,
    placeholder: SharedString,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
    disabled: bool,
}

impl IntoElement for BotsComposerInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for BotsComposerInputHook {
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
        style.size.height = px(44.0).into();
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
        let single_line = self.text.replace('\n', " ↵ ");
        let display: SharedString = if single_line.is_empty() {
            self.placeholder.clone()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() || self.disabled {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = map_newline_offset(&self.text, marked.start).min(display.len());
            let m_end = map_newline_offset(&self.text, marked.end)
                .min(display.len())
                .max(m_start);
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(2.0),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(13.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            map_newline_offset(&self.text, self.selected.end)
        };
        let caret_x = bounds.left() + px(10.0) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.composer_bounds = Some(bounds);
            pane.composer_caret_x = Some(caret_x);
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
        if !self.disabled {
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(bounds.left() + px(10.0), bounds.top() + px(11.0));
            let _ = line.paint(origin, px(20.0), window, cx);
            if self.focused && !self.disabled {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    map_newline_offset(&self.text, self.selected.end)
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(18.0))),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

fn map_newline_offset(raw: &str, raw_offset: usize) -> usize {
    let clamped = raw.floor_char_boundary(raw_offset.min(raw.len()));
    raw[..clamped].replace('\n', " ↵ ").len()
}

impl Render for BotsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let active_bot = self.active_bot().cloned();
        let active_runs = self.active_runs().to_vec();
        let active_walkthrough = self.active_walkthrough().cloned();

        let mut root = div()
            .id("bots-pane")
            .key_context("BotsPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &BotsComposerPaste, _window, cx| {
                this.handle_paste(cx);
            }))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.bg))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(self.render_header(active_bot.as_ref(), palette));

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let main_body = div()
            .flex_1()
            .flex()
            .flex_row()
            .size_full()
            .overflow_hidden()
            .child(self.render_bot_rail(palette, cx))
            .child(self.render_workspace_column(
                active_bot.as_ref(),
                &active_runs,
                active_walkthrough.as_ref(),
                is_focused,
                palette,
                cx,
            ));

        root.child(main_body)
    }
}

impl BotsPane {
    fn render_header(
        &self,
        active_bot: Option<&BotListItemView>,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_toggle_estop = self.callbacks.on_toggle_estop.clone();
        let on_refresh = self.callbacks.on_refresh.clone();
        let on_open_web = self.callbacks.on_open_web_bots.clone();
        let next_estop = !self.estop_active;
        let estop_active = self.estop_active;
        let busy = self.busy;

        let mut left = div()
            .flex()
            .items_center()
            .gap_2()
            .overflow_hidden()
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .child("봇 워크스페이스"),
            )
            .child(
                div()
                    .px_2()
                    .py_0p5()
                    .rounded_full()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .font_family("Menlo")
                    .text_color(rgb(palette.fg3))
                    .whitespace_nowrap()
                    .child(format!("{}개", self.bots.len())),
            );

        if let Some(bot) = active_bot {
            left = left
                .child(status_badge(palette, badge_for_bot_state(&bot.state)))
                .child(status_pill(
                    palette,
                    "◈",
                    autonomy_badge_label(bot.autonomy_level, bot.exec_tier),
                    StatusTone::Sealed,
                ));
        }

        let mut right = div().flex().items_center().gap_1p5().flex_shrink_0();

        if let Some(bot) = active_bot {
            let paused = is_bot_paused(bot);
            let next_state = if paused { "active" } else { "paused" }.to_string();
            let toggle_label = if paused { "재개" } else { "일시정지" };
            let bot_id = bot.bot_id.clone();
            let on_toggle_state = self.callbacks.on_toggle_state.clone();
            right = right.child(
                div()
                    .id("bots-toggle-state-btn")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_color(if busy {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        if !busy {
                            on_toggle_state(bot_id.clone(), next_state.clone());
                        }
                    })
                    .child(toggle_label),
            );
        }

        right = right
            .child(
                div()
                    .id("bots-estop-btn")
                    .px_2p5()
                    .py_1()
                    .rounded_full()
                    .bg(if estop_active {
                        danger_bg
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if estop_active {
                        danger_border
                    } else {
                        rgba(palette.line2)
                    })
                    .text_color(if estop_active {
                        danger_fg
                    } else {
                        rgb(palette.fg2)
                    })
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        on_toggle_estop(next_estop);
                    })
                    .child(if estop_active {
                        "E-STOP 활성"
                    } else {
                        "Engage E-STOP"
                    }),
            )
            .child(
                div()
                    .id("bots-refresh-btn")
                    .px_2()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        on_refresh();
                    })
                    .child("새로고침"),
            )
            .child(
                div()
                    .id("bots-open-web-btn")
                    .px_2p5()
                    .py_1()
                    .rounded_md()
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_color(rgb(palette.fg))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .on_click(move |_, _, _| {
                        on_open_web();
                    })
                    .child("웹에서 열기"),
            );

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .text_xs()
            .child(left)
            .child(right)
    }

    fn render_bot_rail(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> gpui::Div {
        let count = self.bots.len();
        let selected_id = self.selected_bot_id.clone();

        let body = if count == 0 {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_1()
                .px_3()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("등록된 봇이 없습니다")
                .child(
                    div()
                        .text_color(rgb(palette.fg4))
                        .child("웹에서 봇을 추가한 뒤 새로고침하세요."),
                )
        } else {
            div().flex_1().size_full().px_2().py_2().child(
                uniform_list(
                    "bots-selector-list",
                    count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(bot) = this.bots.get(ix) else {
                                continue;
                            };
                            let is_selected = selected_id.as_deref() == Some(bot.bot_id.as_str());
                            rows.push(render_bot_rail_row(ix, bot, is_selected, palette, cx));
                        }
                        rows
                    }),
                )
                .track_scroll(self.bots_scroll.clone())
                .size_full(),
            )
        };

        div()
            .w(px(236.0))
            .h_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .bg(rgb(palette.sunk))
            .border_r_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child("봇 목록"),
            )
            .child(body)
    }

    fn render_workspace_column(
        &self,
        active_bot: Option<&BotListItemView>,
        runs: &[BotRunItemView],
        walkthrough: Option<&BotWalkthroughView>,
        is_focused: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(bot) = active_bot else {
            return div()
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("왼쪽 목록에서 작업할 봇을 선택하세요.");
        };

        let pack_copy = resolve_builtin_pack_copy(bot);
        let display_title = display_bot_title(bot).to_string();

        let mut col = div()
            .flex_1()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(render_bot_overview(bot, &display_title, pack_copy, palette));

        col = col
            .child(self.render_runs_section(runs, palette, cx))
            .child(self.render_composer_section(
                bot,
                runs.len(),
                pack_copy,
                is_focused,
                palette,
                cx,
            ))
            .child(self.render_walkthrough_section(walkthrough, palette, cx));

        col
    }

    fn render_runs_section(
        &self,
        runs: &[BotRunItemView],
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let count = runs.len();
        let selected_run = self
            .selected_run_id
            .as_deref()
            .and_then(|sel| runs.iter().find(|r| r.run_id == sel).cloned());

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .bg(rgb(palette.s1))
            .border_b_1()
            .border_color(rgba(palette.line))
            .text_xs()
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("대화 · 실행 기록"),
            )
            .child(
                div()
                    .font_family("Menlo")
                    .text_color(rgb(palette.fg3))
                    .child(format!("{count}건")),
            );

        let list_body = if count == 0 {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .px_4()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("아직 실행 기록이 없습니다. 아래 시작 프롬프트로 첫 작업을 요청해 보세요.")
        } else {
            let selected_run_id = self.selected_run_id.clone();
            div().flex_1().size_full().px_3().py_2().child(
                uniform_list(
                    "bots-runs-list",
                    count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                        let list = this.active_runs();
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(run) = list.get(ix) else {
                                continue;
                            };
                            let is_sel = selected_run_id.as_deref() == Some(run.run_id.as_str());
                            rows.push(render_run_row(ix, run, is_sel, palette, cx));
                        }
                        rows
                    }),
                )
                .track_scroll(self.runs_scroll.clone())
                .size_full(),
            )
        };

        let mut section = div()
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(header)
            .child(list_body);

        if let Some(detail) = selected_run {
            section = section.child(render_run_detail(detail, palette, cx));
        }

        section
    }

    fn render_composer_section(
        &self,
        bot: &BotListItemView,
        runs_len: usize,
        pack_copy: Option<&'static BuiltinPackCopy>,
        is_focused: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let disabled = self.is_input_disabled();
        let has_text = !self.composer.text().is_empty();
        let can_submit =
            !disabled && !self.composer.text().trim().is_empty() && !self.composer.is_composing();
        let (submit_bg, submit_fg) = primary_action_style(palette, can_submit);
        let current_text = self.composer.text().to_string();

        let placeholder: SharedString = if self.estop_active || is_bot_estopped(bot) {
            "E-STOP이 활성화되어 실행 요청이 잠겨 있습니다.".into()
        } else if is_bot_archived(bot) {
            "보관된 봇입니다. 상단에서 재개한 뒤 요청하세요.".into()
        } else if is_bot_paused(bot) {
            "일시정지된 봇입니다. 상단에서 재개한 뒤 요청하세요.".into()
        } else {
            "봇에게 작업 지시 보내기 (Enter 실행 요청 · Shift+Enter 줄바꿈)".into()
        };

        let mut status_row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("작업 지시"),
                    )
                    .when(has_text, |d| {
                        d.child(
                            div()
                                .id("bots-clear-prompt-btn")
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_color(if disabled {
                                    rgb(palette.fg4)
                                } else {
                                    rgb(palette.fg3)
                                })
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.clear_prompt(cx);
                                }))
                                .child("비우기"),
                        )
                    }),
            );

        if self.estop_active || is_bot_estopped(bot) {
            status_row =
                status_row.child(status_pill(palette, "⊘", "E-STOP 활성", StatusTone::Failed));
        } else if is_bot_archived(bot) {
            status_row = status_row.child(status_pill(palette, "▣", "보관됨", StatusTone::Refusal));
        } else if is_bot_paused(bot) {
            status_row = status_row.child(status_pill(
                palette,
                "⏸",
                "일시 중지됨",
                StatusTone::Refusal,
            ));
        }

        let mut container = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rgb(palette.s1))
            .border_t_1()
            .border_color(rgba(palette.line))
            .child(status_row);

        if runs_len == 0
            && let Some(copy) = pack_copy
        {
            let mut chips = div().flex().flex_wrap().gap_1p5();
            for (idx, starter) in copy.starters.iter().enumerate() {
                let is_active_chip = current_text == *starter;
                let starter_text = *starter;
                chips = chips.child(
                    div()
                        .id(("bots-starter-chip", idx))
                        .px_2p5()
                        .py_1()
                        .rounded_full()
                        .bg(if is_active_chip {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if is_active_chip {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_xs()
                        .font_weight(if is_active_chip {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if disabled {
                            rgb(palette.fg4)
                        } else {
                            rgb(palette.fg)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.pick_starter(starter_text, window, cx);
                        }))
                        .child(starter_text),
                );
            }

            container = container.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.fg3))
                            .child("시작 프롬프트 (클릭하면 입력창에 채워집니다)"),
                    )
                    .child(chips),
            );
        }

        container.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .rounded_lg()
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(if is_focused && !disabled {
                            rgb(palette.ring)
                        } else {
                            rgba(palette.line2)
                        })
                        .child(BotsComposerInputHook {
                            pane: cx.entity().clone(),
                            palette,
                            text: current_text,
                            placeholder,
                            selected: self.composer.selected_range(),
                            marked: self.composer.marked_range(),
                            focused: is_focused,
                            disabled,
                        }),
                )
                .child(
                    div()
                        .id("bots-run-submit-btn")
                        .px_3()
                        .py_2()
                        .rounded_md()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(submit_bg)
                        .text_color(submit_fg)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.trigger_submit(cx);
                        }))
                        .child(if self.busy {
                            "요청 중…"
                        } else {
                            "실행 요청"
                        }),
                ),
        )
    }

    fn render_walkthrough_section(
        &self,
        walkthrough: Option<&BotWalkthroughView>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let stages = summarize_walkthrough_stages(walkthrough);
        let visible_nodes: &[BotWalkthroughNodeView] = walkthrough
            .map(|g| {
                let cap = g.nodes.len().min(MAX_WALKTHROUGH_VISIBLE_NODES);
                &g.nodes[..cap]
            })
            .unwrap_or(&[]);
        let total_count = walkthrough.map(|g| g.total_node_count).unwrap_or(0);
        let hidden_count = total_count.saturating_sub(visible_nodes.len());
        let single_or_empty = total_count <= 1;

        let title = format!(
            "봇 구조 그래프 ({} / {} 노드)",
            visible_nodes.len(),
            total_count
        );
        let subtitle = if single_or_empty {
            "아직 실행 기록이나 산출물이 없어 봇 본체만 표시됩니다. 작업을 실행하면 연결 흐름이 펼쳐집니다."
        } else {
            "봇 본체 · 보안 가드 · 실행/워크트리 · 산출물 · 페이지 연결을 한눈에 보여줍니다."
        };

        let selected_node = self.selected_node_id.as_deref().and_then(|sel| {
            walkthrough.and_then(|g| g.nodes.iter().find(|n| n.node_id == sel).cloned())
        });

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .text_xs()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .overflow_hidden()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.fg3))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(subtitle),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .flex_shrink_0()
                    .when(hidden_count > 0, |d| {
                        d.child(status_pill(
                            palette,
                            "+",
                            format!("{hidden_count}개 생략"),
                            StatusTone::Needs,
                        ))
                    })
                    .when(self.selected_node_id.is_some(), |d| {
                        d.child(
                            div()
                                .id("bots-walkthrough-clear-btn")
                                .px_2()
                                .py_0p5()
                                .rounded_full()
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected_node_id = None;
                                    cx.notify();
                                }))
                                .child("필터 해제"),
                        )
                    })
                    .child(
                        div()
                            .id("bots-walkthrough-toggle-btn")
                            .px_2p5()
                            .py_0p5()
                            .rounded_full()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.walkthrough_expanded = !this.walkthrough_expanded;
                                cx.notify();
                            }))
                            .child(if self.walkthrough_expanded {
                                "접기"
                            } else {
                                "그래프 펼치기"
                            }),
                    ),
            );

        let mut stage_row = div().flex().flex_row().gap_1p5().w_full();
        for stage in stages {
            let active = stage.count > 0;
            let accent_hex = palette.tone_hex(stage.tone);
            let count_text = if active {
                format!("{}개 활성", stage.count)
            } else {
                "아직 없음".to_string()
            };
            stage_row = stage_row.child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_2()
                    .py_1p5()
                    .rounded_lg()
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.tint_border(accent_hex)
                    } else {
                        rgba(palette.line)
                    })
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(div().size(px(7.0)).rounded_full().bg(rgb(accent_hex)))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .whitespace_nowrap()
                                            .child(stage.label),
                                    ),
                            )
                            .child(
                                div()
                                    .font_family("Menlo")
                                    .text_color(if active {
                                        rgb(palette.fg2)
                                    } else {
                                        rgb(palette.fg4)
                                    })
                                    .whitespace_nowrap()
                                    .child(count_text),
                            ),
                    )
                    .child(
                        div()
                            .text_color(rgb(palette.fg3))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(stage.hint),
                    ),
            );
        }

        let mut section = div()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_2()
            .bg(rgb(palette.s1))
            .border_t_1()
            .border_color(rgba(palette.line2))
            .child(header)
            .child(stage_row);

        if self.walkthrough_expanded && !visible_nodes.is_empty() {
            let mut chips = div().flex().flex_wrap().gap_1p5();
            for (idx, node) in visible_nodes.iter().enumerate() {
                let is_selected = self.selected_node_id.as_deref() == Some(node.node_id.as_str());
                let tone = walkthrough_kind_tone(&node.kind);
                let accent_hex = palette.tone_hex(tone);
                let human_gate = is_walkthrough_human_gate(&node.kind);
                let gate_badge = if human_gate {
                    "승인 필요"
                } else {
                    "자동"
                };
                let gate_tone = if human_gate {
                    StatusTone::Needs
                } else {
                    StatusTone::Done
                };
                let node_id_for_click = node.node_id.clone();

                chips = chips.child(
                    div()
                        .id(("bots-walkthrough-node", idx))
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2()
                        .py_1()
                        .rounded_lg()
                        .bg(if is_selected {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .border_1()
                        .border_color(if is_selected {
                            palette.active_border()
                        } else {
                            palette.tint_border(accent_hex)
                        })
                        .text_xs()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected_node_id = if this.selected_node_id.as_deref()
                                == Some(node_id_for_click.as_str())
                            {
                                None
                            } else {
                                Some(node_id_for_click.clone())
                            };
                            cx.notify();
                        }))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(node.label.clone()),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_color(rgb(palette.fg3))
                                .child(format!(
                                    "{} ({})",
                                    walkthrough_kind_label(&node.kind),
                                    node.file_paths.len()
                                )),
                        )
                        .child(status_pill(palette, "•", gate_badge, gate_tone)),
                );
            }
            section = section.child(chips);
        }

        if let Some(node) = selected_node {
            section = section.child(render_walkthrough_node_detail(node, palette));
        }

        section
    }
}

fn render_bot_rail_row(
    ix: usize,
    bot: &BotListItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<BotsPane>,
) -> gpui::Stateful<gpui::Div> {
    let title = display_bot_title(bot).to_string();
    let bot_id = bot.bot_id.clone();
    let state_spec = badge_for_bot_state(&bot.state);
    let card_bg = if is_selected { palette.s2 } else { palette.s1 };
    let border = if is_selected {
        palette.active_border()
    } else {
        rgba(palette.line)
    };
    let dot_hex = palette.agents[ix % palette.agents.len()];

    div()
        .id(("bots-rail-wrap", ix))
        .h(px(64.0))
        .w_full()
        .pb(px(4.0))
        .overflow_hidden()
        .child(
            div()
                .id(("bots-rail-row", ix))
                .h_full()
                .w_full()
                .overflow_hidden()
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(card_bg))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_bot(bot_id.clone(), cx);
                }))
                .flex()
                .flex_col()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .overflow_hidden()
                                .child(div().size(px(7.0)).rounded_full().bg(rgb(dot_hex)))
                                .child(
                                    div()
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(title),
                                ),
                        )
                        .child(status_badge(palette, state_spec)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1()
                        .font_family("Menlo")
                        .text_color(rgb(palette.fg3))
                        .overflow_hidden()
                        .child(div().overflow_hidden().whitespace_nowrap().child(format!(
                            "{} · L{}/T{}",
                            bot.role, bot.autonomy_level, bot.exec_tier
                        )))
                        .when(bot.is_primary, |d| {
                            d.child(
                                div()
                                    .text_color(rgb(palette.ember))
                                    .whitespace_nowrap()
                                    .child("기본"),
                            )
                        }),
                ),
        )
}

fn render_bot_overview(
    bot: &BotListItemView,
    display_title: &str,
    pack_copy: Option<&'static BuiltinPackCopy>,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let mut header_line = div()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .overflow_hidden()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .child(display_title.to_string()),
                )
                .when(display_title != bot.name, |d| {
                    d.child(
                        div()
                            .font_family("Menlo")
                            .text_color(rgb(palette.fg4))
                            .whitespace_nowrap()
                            .child(bot.name.clone()),
                    )
                }),
        )
        .child(
            div()
                .font_family("Menlo")
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(format!("role: {} · id: {}", bot.role, bot.bot_id)),
        );

    if let Some(copy) = pack_copy {
        header_line = header_line.child(status_pill(palette, "★", copy.pack_id, StatusTone::Human));
    }

    let mut box_div = div()
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .bg(rgb(palette.s2))
        .border_b_1()
        .border_color(rgba(palette.line))
        .text_xs()
        .child(header_line);

    if let Some(copy) = pack_copy {
        box_div = box_div.child(
            div()
                .flex()
                .items_start()
                .gap_1p5()
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child("설명:"),
                )
                .child(div().text_color(rgb(palette.fg2)).child(copy.summary)),
        );
    }

    box_div
}

fn render_run_row(
    ix: usize,
    run: &BotRunItemView,
    is_selected: bool,
    palette: &'static ThemePalette,
    cx: &mut Context<BotsPane>,
) -> gpui::Stateful<gpui::Div> {
    let spec = badge_for_run_state(&run.state);
    let run_id_for_click = run.run_id.clone();
    let summary_text = run
        .summary
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("요약 없음")
        .to_string();
    let card_bg = if is_selected { palette.s2 } else { palette.s1 };
    let border = if is_selected {
        palette.active_border()
    } else {
        rgba(palette.line)
    };

    div()
        .id(("bots-run-wrap", ix))
        .h(px(82.0))
        .w_full()
        .pb(px(6.0))
        .overflow_hidden()
        .child(
            div()
                .id(("bots-run-row", ix))
                .h_full()
                .w_full()
                .overflow_hidden()
                .px_3()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(card_bg))
                .border_1()
                .border_color(border)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_run_id =
                        if this.selected_run_id.as_deref() == Some(run_id_for_click.as_str()) {
                            None
                        } else {
                            Some(run_id_for_click.clone())
                        };
                    cx.notify();
                }))
                .flex()
                .flex_col()
                .justify_between()
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .overflow_hidden()
                                .child(status_badge(palette, spec))
                                .child(
                                    div()
                                        .font_family("Menlo")
                                        .text_color(rgb(palette.fg3))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(run.run_id.clone()),
                                ),
                        )
                        .child(
                            div()
                                .font_family("Menlo")
                                .text_color(rgb(palette.fg4))
                                .whitespace_nowrap()
                                .child(format_run_timestamp(run.created_at)),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(run.prompt.clone()),
                )
                .child(
                    div()
                        .w_full()
                        .text_color(rgb(palette.fg3))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(summary_text),
                ),
        )
}

fn render_run_detail(
    run: BotRunItemView,
    palette: &'static ThemePalette,
    cx: &mut Context<BotsPane>,
) -> gpui::Div {
    let spec = badge_for_run_state(&run.state);
    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .p_3()
        .bg(rgb(palette.s2))
        .border_t_1()
        .border_color(rgba(palette.line2))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(status_badge(palette, spec))
                        .child(
                            div()
                                .font_family("Menlo")
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(run.run_id),
                        ),
                )
                .child(
                    div()
                        .id("bots-run-detail-close")
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg3))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_run_id = None;
                            cx.notify();
                        }))
                        .child("닫기"),
                ),
        )
        .child(
            div()
                .p_2()
                .rounded_lg()
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg))
                .max_h(px(120.0))
                .overflow_hidden()
                .child(run.prompt),
        )
        .when_some(
            run.summary.filter(|s| !s.trim().is_empty()),
            |d, summary| {
                d.child(
                    div()
                        .p_2()
                        .rounded_lg()
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg2))
                        .max_h(px(120.0))
                        .overflow_hidden()
                        .child(summary),
                )
            },
        )
}

fn render_walkthrough_node_detail(
    node: BotWalkthroughNodeView,
    palette: &'static ThemePalette,
) -> gpui::Div {
    let human_gate = is_walkthrough_human_gate(&node.kind);
    let gate_help = if human_gate {
        "사람 확인·승인 필요 단계"
    } else {
        "자동 실행 단계"
    };
    let gate_tone = if human_gate {
        StatusTone::Needs
    } else {
        StatusTone::Done
    };

    let mut files_row = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_1()
        .child(div().text_color(rgb(palette.fg3)).child("연결 파일:"));
    for path in &node.file_paths {
        files_row = files_row.child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded_md()
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .font_family("Menlo")
                .text_color(rgb(palette.fg))
                .child(path.clone()),
        );
    }

    div()
        .flex()
        .flex_col()
        .gap_1p5()
        .p_2p5()
        .rounded_lg()
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(node.label),
                        )
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_full()
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .font_family("Menlo")
                                .text_color(rgb(palette.fg3))
                                .child(walkthrough_kind_label(&node.kind)),
                        ),
                )
                .child(status_pill(palette, "◈", gate_help, gate_tone)),
        )
        .when(!node.summary.trim().is_empty(), |d| {
            d.child(div().text_color(rgb(palette.fg2)).child(node.summary))
        })
        .when(!node.file_paths.is_empty(), |d| d.child(files_row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_bot(
        bot_id: &str,
        name: &str,
        role: &str,
        origin_template_id: Option<&str>,
        state: &str,
    ) -> BotListItemView {
        BotListItemView {
            bot_id: bot_id.to_string(),
            name: name.to_string(),
            role: role.to_string(),
            origin_template_id: origin_template_id.map(str::to_string),
            state: state.to_string(),
            autonomy_level: 1,
            exec_tier: 1,
            is_primary: false,
        }
    }

    #[test]
    fn resolve_builtin_pack_copy_covers_all_8_packs_by_origin_template_id() {
        let cases = [
            ("research_watch", "자료 조사·모니터링 봇"),
            ("content_studio", "콘텐츠 스튜디오 봇"),
            ("inbox_triage", "받은편지함·일정 초안 봇"),
            ("ops_incident", "운영·장애 분류 봇"),
            ("data_analyst", "데이터 분석 봇"),
            ("coding_coordinator", "코딩 조정 봇"),
            ("tinkerbot", "TinkerBot (HTTP 도구 명세 작성)"),
            ("eggbot", "Dr. Eggbot (0-LLM 루틴 진단)"),
        ];
        for (template_id, expected_title) in cases {
            let bot = sample_bot("b1", "Custom Name", "any_role", Some(template_id), "active");
            let copy = resolve_builtin_pack_copy(&bot).expect("builtin pack should resolve");
            assert_eq!(copy.pack_id, template_id);
            assert_eq!(copy.title, expected_title);
            assert!(!copy.summary.is_empty());
            assert!(!copy.starters[0].is_empty());
            assert!(!copy.starters[1].is_empty());
        }

        let hyphenated = sample_bot(
            "b2",
            "My Research",
            "custom",
            Some("RESEARCH-WATCH"),
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&hyphenated).map(|c| c.pack_id),
            Some("research_watch")
        );
    }

    #[test]
    fn resolve_builtin_pack_copy_legacy_role_plus_alias_and_collision_isolation() {
        let legacy_en = sample_bot(
            "legacy-1",
            "Data Analyst Bot",
            "data_analysis",
            None,
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&legacy_en).map(|c| c.pack_id),
            Some("data_analyst")
        );

        let legacy_ko = sample_bot(
            "legacy-2",
            "받은함·일정 초안 봇",
            "inbox-calendar-draft",
            Some("   "),
            "active",
        );
        assert_eq!(
            resolve_builtin_pack_copy(&legacy_ko).map(|c| c.pack_id),
            Some("inbox_triage")
        );

        let colliding_custom = sample_bot(
            "custom-1",
            "Data Analyst Bot",
            "custom_marketing",
            None,
            "active",
        );
        assert_eq!(resolve_builtin_pack_copy(&colliding_custom), None);

        let missing_role_custom = sample_bot("custom-2", "코딩 조정 봇", "", None, "active");
        assert_eq!(resolve_builtin_pack_copy(&missing_role_custom), None);

        let explicit_custom_template = sample_bot(
            "custom-3",
            "Data Analyst Bot",
            "data_analysis",
            Some("my_custom_tpl"),
            "active",
        );
        assert_eq!(resolve_builtin_pack_copy(&explicit_custom_template), None);
    }

    #[test]
    fn starter_autofill_state_machine_respects_edits_clear_pause_estop_and_runs() {
        let mut composer = ComposerBuffer::new();
        let mut state = StarterAutoFillState::default();

        let research_bot = sample_bot(
            "bot-research",
            "Research",
            "research_watch",
            Some("research_watch"),
            "active",
        );
        let data_bot = sample_bot(
            "bot-data",
            "Data",
            "data_analysis",
            Some("data_analyst"),
            "active",
        );
        let custom_bot = sample_bot("bot-custom", "My Custom", "custom", None, "active");

        let research_starter = resolve_builtin_pack_copy(&research_bot).unwrap().starters[0];
        let data_starter = resolve_builtin_pack_copy(&data_bot).unwrap().starters[0];

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), data_starter);

        state.sync(&mut composer, Some(&data_bot), 1, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), data_starter);

        state.clear_prompt(&mut composer, Some(&data_bot.bot_id));
        assert_eq!(composer.text(), "");
        state.sync(&mut composer, Some(&data_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.mark_manual_edit(Some(&research_bot.bot_id));
        composer.replace_text_in_range(None, " 추가 조건");
        let manual_text = composer.text().to_string();
        state.sync(&mut composer, Some(&research_bot), 2, false);
        assert_eq!(composer.text(), manual_text);
        state.sync(&mut composer, Some(&research_bot), 0, true);
        assert_eq!(composer.text(), manual_text);

        composer.clear();
        state = StarterAutoFillState::default();
        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        state.sync(&mut composer, Some(&research_bot), 0, true);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);

        let paused_bot = sample_bot(
            "bot-research",
            "Research",
            "research_watch",
            Some("research_watch"),
            "paused",
        );
        state.sync(&mut composer, Some(&paused_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), research_starter);
        state.sync(&mut composer, Some(&custom_bot), 0, false);
        assert_eq!(composer.text(), "");

        state.sync(&mut composer, Some(&research_bot), 0, false);
        let second_starter = resolve_builtin_pack_copy(&research_bot).unwrap().starters[1];
        state.pick_starter(&mut composer, Some(&research_bot.bot_id), second_starter);
        assert_eq!(composer.text(), second_starter);
        state.sync(&mut composer, Some(&research_bot), 0, false);
        assert_eq!(composer.text(), second_starter);
        state.sync(&mut composer, Some(&research_bot), 1, false);
        assert_eq!(composer.text(), second_starter);
    }

    #[test]
    fn composer_ime_and_newline_offset_guard_multibyte_korean() {
        let mut composer = ComposerBuffer::new();
        composer.replace_text_in_range(None, "첫째줄\n둘째");
        composer.replace_and_mark_text_in_range(None, "한", Some(1..1));
        assert!(composer.is_composing());
        let marked = composer.marked_range().expect("marked range");
        let start = map_newline_offset(composer.text(), marked.start);
        let end = map_newline_offset(composer.text(), marked.end);
        assert!(end > start);
        assert_eq!(&composer.text().replace('\n', " ↵ ")[start..end], "한");
    }

    #[test]
    fn summarize_walkthrough_stages_counts_all_five_stages() {
        let empty = summarize_walkthrough_stages(None);
        assert_eq!(
            empty.map(|s| (s.kind, s.label, s.hint, s.count)),
            [
                ("entry", "본체", "봇 지침(SOUL)", 0),
                ("guard", "가드", "권한 탭에서 설정", 0),
                ("module", "실행", "작업 실행 시 생성", 0),
                ("store", "산출물", "완료 산출물·증거", 0),
                ("ui", "페이지", "생성된 결과 페이지", 0),
            ]
        );

        let graph = BotWalkthroughView {
            total_node_count: 7,
            nodes: vec![
                BotWalkthroughNodeView {
                    node_id: "n1".into(),
                    label: "SOUL".into(),
                    kind: "entry".into(),
                    summary: "본체".into(),
                    file_paths: vec!["SOUL.md".into()],
                },
                BotWalkthroughNodeView {
                    node_id: "n2".into(),
                    label: "Policy".into(),
                    kind: "GUARD".into(),
                    summary: "가드".into(),
                    file_paths: vec![],
                },
                BotWalkthroughNodeView {
                    node_id: "n3".into(),
                    label: "Run 1".into(),
                    kind: "module".into(),
                    summary: "실행".into(),
                    file_paths: vec!["run.json".into()],
                },
                BotWalkthroughNodeView {
                    node_id: "n4".into(),
                    label: "Run 2".into(),
                    kind: "module".into(),
                    summary: "실행".into(),
                    file_paths: vec![],
                },
                BotWalkthroughNodeView {
                    node_id: "n5".into(),
                    label: "Report".into(),
                    kind: "store".into(),
                    summary: "산출물".into(),
                    file_paths: vec!["report.md".into()],
                },
                BotWalkthroughNodeView {
                    node_id: "n6".into(),
                    label: "Page".into(),
                    kind: "ui".into(),
                    summary: "페이지".into(),
                    file_paths: vec!["page.html".into()],
                },
                BotWalkthroughNodeView {
                    node_id: "n7".into(),
                    label: "Check".into(),
                    kind: "test".into(),
                    summary: "검증".into(),
                    file_paths: vec![],
                },
            ],
        };

        let summary = summarize_walkthrough_stages(Some(&graph));
        assert_eq!(summary.map(|s| s.count), [1, 1, 2, 1, 1]);
        assert!(is_walkthrough_human_gate("guard"));
        assert!(is_walkthrough_human_gate("ui"));
        assert!(!is_walkthrough_human_gate("entry"));
        assert!(!is_walkthrough_human_gate("module"));
        assert!(!is_walkthrough_human_gate("store"));
    }

    #[test]
    fn maps_server_bot_states_and_run_fsm_states() {
        let active_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "active",
        );
        let paused_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "paused",
        );
        let estopped_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "estopped",
        );
        let archived_bot = sample_bot(
            "b1",
            "Bot",
            "research_watch",
            Some("research_watch"),
            "archived",
        );

        assert!(!is_bot_paused(&active_bot));
        assert!(is_bot_paused(&paused_bot));
        assert!(is_bot_paused(&estopped_bot));
        assert!(is_bot_paused(&archived_bot));

        assert_eq!(badge_for_bot_state("active").tone, StatusTone::Done);
        assert_eq!(badge_for_bot_state("paused").label, "일시정지");
        assert_eq!(badge_for_bot_state("estopped").label, "E-STOP");
        assert_eq!(badge_for_bot_state("estopped").tone, StatusTone::Failed);
        assert_eq!(badge_for_bot_state("archived").label, "보관됨");
        assert_eq!(badge_for_bot_state("archived").tone, StatusTone::Refusal);

        let mut composer = ComposerBuffer::new();
        let mut auto_fill = StarterAutoFillState::default();
        auto_fill.sync(&mut composer, Some(&active_bot), 0, false);
        assert!(!composer.text().is_empty());
        auto_fill.sync(&mut composer, Some(&estopped_bot), 0, false);
        assert_eq!(composer.text(), "");
        auto_fill.sync(&mut composer, Some(&active_bot), 0, false);
        assert!(!composer.text().is_empty());
        auto_fill.sync(&mut composer, Some(&archived_bot), 0, false);
        assert_eq!(composer.text(), "");

        for waiting_state in [
            "QUEUED",
            "WAITING_APPROVAL",
            "WAITING_HUMAN_WALL",
            "WAITING_DELEGATION",
            "AWAITING_SIGNOFF",
            "NEEDS_YOU",
        ] {
            let spec = badge_for_run_state(waiting_state);
            assert_eq!(spec.label, "대기 중", "state {waiting_state}");
            assert_eq!(spec.tone, StatusTone::Needs, "state {waiting_state}");
        }

        for running_state in ["PRECHECK", "RUNNING", "VERIFYING"] {
            let spec = badge_for_run_state(running_state);
            assert_eq!(spec.label, "실행 중", "state {running_state}");
            assert_eq!(spec.tone, StatusTone::Running, "state {running_state}");
        }

        let quiet = badge_for_run_state("QUIET_SKIP");
        assert_eq!(quiet.label, "변경 없음");
        assert_eq!(quiet.tone, StatusTone::Idle);

        let estopped_run = badge_for_run_state("ESTOPPED");
        assert_eq!(estopped_run.label, "E-STOP");
        assert_eq!(estopped_run.tone, StatusTone::Failed);

        let done_run = badge_for_run_state("DONE");
        assert_eq!(done_run.label, "완료");
        assert_eq!(done_run.tone, StatusTone::Done);

        let failed_run = badge_for_run_state("FAILED");
        assert_eq!(failed_run.label, "실패");
        assert_eq!(failed_run.tone, StatusTone::Failed);

        let cancelled_run = badge_for_run_state("CANCELLED");
        assert_eq!(cancelled_run.label, "취소됨");
        assert_eq!(cancelled_run.tone, StatusTone::Refusal);
    }
}
