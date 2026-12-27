use crate::theme::{component_size, dim, modal_layout};
use crate::ui_components::{
    render_body_title_bold, render_danger_notice, render_fill_column_compact,
    render_fill_column_sm, render_fill_row, render_fixed_row_between, render_fixed_wrap_row_tight,
    render_label_semibold_muted, render_padded_section_column, render_row_between,
    render_row_between_clamped, render_sunk_compact_card, render_truncated_body_title,
    render_wrap_row_between_clamped, render_wrap_row_between_fit, render_wrap_row_tight_clamped,
};
use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::bots::{BotSubagentConfig, BotSubagentSpec};
use desk_protocol::{
    BotCapabilityInput, BotCreateOptionsResponse, BotExecHostOption, BotPatchRequest,
    CreateBotRequest, CreateRoomRequest, ProviderAccountWithStatus, ProviderDescriptorDto,
    ProviderRegistry, RoomMode,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::bot_avatars::{
    PRESET_COUNT, PRESET_NAMES, ResolvedBotAvatar, import_custom_avatar_file,
    render_custom_avatar_image, render_resolved_bot_avatar, resolve_bot_avatar,
};
use crate::bot_import_views::{
    AddBotImportHandlers, AddBotTab, GalleryImportState, ImportInputMode, render_gallery_tab,
    render_import_tab,
};
use crate::composer::{
    ComposerBuffer, CursorBlink, MAX_MULTILINE_CANVAS_BYTES, MAX_SINGLE_LINE_CANVAS_BYTES,
    build_composer_text_runs, clamp_composer_scroll, clamp_multiline_canvas_text,
    clamp_single_line_canvas_text, compute_wrapped_caret, paint_wrapped_selection,
};
use crate::icons::{IconName, icon_svg};
use crate::model_picker::{PickerModelOption, PickerProvider, effort_label_ko};
use crate::selectable_text::selection_highlight_color;
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius,
    space, type_scale,
};
use crate::ui_components::render_bot_model_badge;

mod deep_drill_prompts;
mod templates;
pub use templates::*;

use crate::ui_components::{BotExecutionMode, DEEP_DRILL_SLUG};

actions!(desk_add_bot, [AddBotPaste]);

pub const DEFAULT_BOT_ROLE: &str = "사용자의 요청을 정리하고 안전하게 처리하는 업무 도우미입니다.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddBotModalMode {
    #[default]
    Picker,
    CreateForm,
    EditInstructions,
    #[allow(dead_code)]
    EditSubagents,
    ImportPack,
    CreateRoom,
}

pub const MAX_SUBAGENT_SLOTS: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubagentModeChoice {
    #[default]
    Auto,
    Manual,
    Off,
}

impl SubagentModeChoice {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Manual, Self::Off];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Manual => "manual",
            Self::Off => "off",
        }
    }

    #[allow(dead_code)]
    pub fn from_wire(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "off" => Self::Off,
            "manual" => Self::Manual,
            _ => Self::Auto,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "자동 (구독 2개 이상)",
            Self::Manual => "직접 지정",
            Self::Off => "끄기",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SubagentEffortChoice {
    pub wire: Option<&'static str>,
    pub label: &'static str,
}

pub const SUBAGENT_EFFORT_CHOICES: [SubagentEffortChoice; 5] = [
    SubagentEffortChoice {
        wire: None,
        label: "기본",
    },
    SubagentEffortChoice {
        wire: Some("low"),
        label: "낮음",
    },
    SubagentEffortChoice {
        wire: Some("medium"),
        label: "중간",
    },
    SubagentEffortChoice {
        wire: Some("high"),
        label: "높음",
    },
    SubagentEffortChoice {
        wire: Some("xhigh"),
        label: "최고",
    },
];

pub const SUBAGENT_ROLE_PRESETS: [&str; 3] = ["코드 구현", "검증 · 리뷰", "자료 조사"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentSlotDraft {
    pub harness: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account_id: Option<String>,
    pub role_composer: ComposerBuffer,
}

impl SubagentSlotDraft {
    pub fn with_harness(harness: String, default_model: Option<String>) -> Self {
        Self {
            harness,
            model: default_model,
            effort: None,
            account_id: None,
            role_composer: ComposerBuffer::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomPresetHarnessProfile {
    ReasoningOrPrimary,
    AlternateProvider,
    CodingDelegation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomPresetBotTemplate {
    pub slug_base: &'static str,
    pub display_name: &'static str,
    pub harness_profile: RoomPresetHarnessProfile,
    pub role: &'static str,
    pub instructions: &'static str,
    pub execution_mode: &'static str,
}

impl RoomPresetBotTemplate {
    pub fn resolve_harness(self, registry: &ProviderRegistry) -> Option<String> {
        let descriptors = registry.descriptors();
        let primary = descriptors
            .iter()
            .find(|d| d.enabled && d.capabilities.auto_fallback && d.capabilities.reasoning_effort)
            .or_else(|| {
                descriptors
                    .iter()
                    .find(|d| d.enabled && d.capabilities.auto_fallback)
            })
            .or_else(|| descriptors.iter().find(|d| d.enabled))
            .or_else(|| descriptors.first())
            .map(|d| d.id.clone());
        let coding = descriptors
            .iter()
            .find(|d| {
                d.enabled
                    && d.capabilities.af_coding_delegation
                    && primary.as_deref() != Some(d.id.as_str())
            })
            .or_else(|| {
                descriptors
                    .iter()
                    .find(|d| d.enabled && d.capabilities.af_coding_delegation)
            })
            .map(|d| d.id.clone())
            .or_else(|| primary.clone());
        match self.harness_profile {
            RoomPresetHarnessProfile::ReasoningOrPrimary => primary,
            RoomPresetHarnessProfile::AlternateProvider => descriptors
                .iter()
                .find(|d| {
                    d.enabled
                        && primary.as_deref() != Some(d.id.as_str())
                        && coding.as_deref() != Some(d.id.as_str())
                })
                .or_else(|| {
                    descriptors
                        .iter()
                        .find(|d| d.enabled && primary.as_deref() != Some(d.id.as_str()))
                })
                .map(|d| d.id.clone())
                .or(primary),
            RoomPresetHarnessProfile::CodingDelegation => coding,
        }
    }

    pub fn to_spec(
        self,
        registry: &ProviderRegistry,
        avatar_index: usize,
    ) -> Option<PresetBotSpec> {
        let agent_harness = self.resolve_harness(registry)?;
        Some(PresetBotSpec {
            slug_base: self.slug_base.to_string(),
            display_name: self.display_name.to_string(),
            agent_harness,
            role: self.role.to_string(),
            instructions_md: self.instructions.to_string(),
            execution_mode: self.execution_mode.to_string(),
            avatar_seed: format!("preset:{}", avatar_index % PRESET_COUNT),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetBotSpec {
    pub slug_base: String,
    pub display_name: String,
    pub agent_harness: String,
    pub role: String,
    pub instructions_md: String,
    pub execution_mode: String,
    pub avatar_seed: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetRoomProvisionPlan {
    pub room_name: String,
    pub mode: RoomMode,
    pub max_hops: Option<u32>,
    pub starter_prompt: Option<String>,
    pub helper_bots: Vec<PresetBotSpec>,
    pub member_bots: Vec<PresetBotSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomPresetStarter {
    pub title: &'static str,
    pub mode: RoomMode,
    pub description: &'static str,
    pub starter: &'static str,
    pub helper_bots: &'static [RoomPresetBotTemplate],
    pub member_bots: &'static [RoomPresetBotTemplate],
}

impl RoomPresetStarter {
    pub fn is_team_preset(&self) -> bool {
        !self.member_bots.is_empty()
    }
}

const PRESET_DEEP_DRILL_HELPER: [RoomPresetBotTemplate; 1] = [RoomPresetBotTemplate {
    slug_base: DEEP_DRILL_SLUG,
    display_name: "딥 드릴",
    harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
    role: "심층 리서치 전담",
    instructions: DEEP_DRILL_DEFAULT_INSTRUCTIONS,
    execution_mode: BotExecutionMode::RewriteAndExecute.as_str(),
}];

const PRESET_NEW_BIZ_MEMBERS: [RoomPresetBotTemplate; 3] = [
    RoomPresetBotTemplate {
        slug_base: MARKET_RESEARCH_SLUG,
        display_name: "시장조사 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "시장·경쟁 분석",
        instructions: MARKET_RESEARCH_DEFAULT_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "redteam-verifier",
        display_name: "레드팀 검증 봇",
        harness_profile: RoomPresetHarnessProfile::CodingDelegation,
        role: "리스크·반론 검증",
        instructions: ROOM_REDTEAM_VERIFIER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "ui-design-bot",
        display_name: "UI 디자인 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "4플랫폼 목업·UX 설계",
        instructions: UI_DESIGN_DEFAULT_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

const PRESET_PRD_REVIEW_MEMBERS: [RoomPresetBotTemplate; 3] = [
    RoomPresetBotTemplate {
        slug_base: "spec-drafter",
        display_name: "스펙 초안 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "1페이지 PRD 작성",
        instructions: ROOM_SPEC_DRAFTER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "arch-security-critic",
        display_name: "아키텍처·보안 비평 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "구조·보안·비용 점검",
        instructions: ROOM_ARCH_SECURITY_CRITIC_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "impl-task-splitter",
        display_name: "구현·태스크 분해 봇",
        harness_profile: RoomPresetHarnessProfile::CodingDelegation,
        role: "파일 단위 작업·테스트 분해",
        instructions: ROOM_IMPL_TASK_SPLITTER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

const PRESET_UI_LOOP_MEMBERS: [RoomPresetBotTemplate; 2] = [
    RoomPresetBotTemplate {
        slug_base: "ui-design-bot",
        display_name: "UI 디자인 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "4플랫폼 시안·프리뷰 생성",
        instructions: UI_DESIGN_DEFAULT_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "usability-a11y-critic",
        display_name: "사용성·접근성 비평 봇",
        harness_profile: RoomPresetHarnessProfile::CodingDelegation,
        role: "접근성·사용성 비평",
        instructions: ROOM_USABILITY_A11Y_CRITIC_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

const PRESET_VOC_PRIORITY_MEMBERS: [RoomPresetBotTemplate; 3] = [
    RoomPresetBotTemplate {
        slug_base: "feedback-summary",
        display_name: "피드백 요약 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "VOC·이슈 클러스터링",
        instructions: ROOM_FEEDBACK_SUMMARY_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "support-bug-triage",
        display_name: "지원·버그 분류 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "치명적 결함 분리",
        instructions: ROOM_SUPPORT_BUG_TRIAGE_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "product-strategy-pm",
        display_name: "제품 전략(PM) 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "주간 우선순위 확정",
        instructions: ROOM_PRODUCT_STRATEGY_PM_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

const PRESET_LAUNCH_GONOGO_MEMBERS: [RoomPresetBotTemplate; 3] = [
    RoomPresetBotTemplate {
        slug_base: "qa-verifier",
        display_name: "QA 검증 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "핵심 플로우·회귀 점검",
        instructions: QA_VERIFIER_DEFAULT_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "sec-ops-risk",
        display_name: "보안·운영 리스크 봇",
        harness_profile: RoomPresetHarnessProfile::CodingDelegation,
        role: "보안·롤백·장애 점검",
        instructions: ROOM_SEC_OPS_RISK_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "launch-decision-pm",
        display_name: "출시 판정(PM) 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "Go / No-Go 최종 판정",
        instructions: ROOM_LAUNCH_DECISION_PM_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

const PRESET_IDEA_TO_MVP_MEMBERS: [RoomPresetBotTemplate; 4] = [
    RoomPresetBotTemplate {
        slug_base: "idea-scout",
        display_name: "아이템 발굴 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "신규 아이템·시장 빈틈 발굴",
        instructions: ROOM_IDEA_SCOUT_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "mvp-prd-planner",
        display_name: "심플 MVP 기획 봇",
        harness_profile: RoomPresetHarnessProfile::AlternateProvider,
        role: "1페이지 PRD·화면 스펙",
        instructions: ROOM_MVP_PRD_PLANNER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "mvp-app-builder",
        display_name: "심플 앱/웹 빌더 봇",
        harness_profile: RoomPresetHarnessProfile::CodingDelegation,
        role: "심플 웹/앱 구현·자동 테스트",
        instructions: ROOM_MVP_APP_BUILDER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    RoomPresetBotTemplate {
        slug_base: "mvp-qa-verifier",
        display_name: "QA·출시 검증 봇",
        harness_profile: RoomPresetHarnessProfile::ReasoningOrPrimary,
        role: "실동작 QA·엣지 케이스 검증",
        instructions: ROOM_MVP_QA_VERIFIER_INSTRUCTIONS,
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

pub const ROOM_PRESET_STARTERS: [RoomPresetStarter; 9] = [
    RoomPresetStarter {
        title: "신사업·기능 검증 파이프라인",
        mode: RoomMode::Pipeline,
        description: "시장 조사부터 반론 검증, 화면 시안까지 한 번에 이어서 검토합니다.",
        starter: "신사업 또는 신규 기능 아이디어를 입력하면 시장 조사, 리스크 반론 검증, 핵심 화면 시안 순서로 검토해 주세요.",
        helper_bots: &PRESET_DEEP_DRILL_HELPER,
        member_bots: &PRESET_NEW_BIZ_MEMBERS,
    },
    RoomPresetStarter {
        title: "아이디어 → PRD → 구현 리뷰 파이프라인",
        mode: RoomMode::Pipeline,
        description: "아이디어를 1페이지 기획서로 묶고 구조·보안 점검 뒤 작업 목록으로 나눕니다.",
        starter: "구현하려는 기능 아이디어를 바탕으로 1페이지 PRD, 구조·보안 점검, 파일 단위 작업과 테스트 목록을 순서대로 정리해 주세요.",
        helper_bots: &[],
        member_bots: &PRESET_PRD_REVIEW_MEMBERS,
    },
    RoomPresetStarter {
        title: "UI/UX 시안 교차 고도화 루프",
        mode: RoomMode::Pipeline,
        description: "시안 제작 봇과 사용성·접근성 비평 봇이 번갈아 시안을 다듬습니다.",
        starter: "대상 화면의 목적과 주요 동작을 확인해 초안 시안을 만들고, 접근성·좁은 화면 비평을 반영해 다듬어 주세요.",
        helper_bots: &[],
        member_bots: &PRESET_UI_LOOP_MEMBERS,
    },
    RoomPresetStarter {
        title: "고객 피드백 → 우선순위 → 릴리스 기획 회의",
        mode: RoomMode::Standup,
        description: "고객 의견과 결함 보고를 모아 이번 주 우선순위를 정합니다.",
        starter: "최근 고객 피드백과 버그 보고를 모아 반복 문제, 치명적 결함, 이번 주 Top 3 우선순위를 순서대로 보고해 주세요.",
        helper_bots: &[],
        member_bots: &PRESET_VOC_PRIORITY_MEMBERS,
    },
    RoomPresetStarter {
        title: "런칭 전 최종 점검실 (Go / No-Go)",
        mode: RoomMode::Standup,
        description: "QA, 보안·운영 위험, 최종 출시 판정까지 한 자리에서 점검합니다.",
        starter: "출시 대상 변경 사항에 대해 기능 회귀, 보안·복구 계획, 최종 출시 판정(Go / 조건부 Go / No-Go)을 차례로 보고해 주세요.",
        helper_bots: &[],
        member_bots: &PRESET_LAUNCH_GONOGO_MEMBERS,
    },
    RoomPresetStarter {
        title: "아이템 발굴 → PRD → 심플 앱/웹 빌드",
        mode: RoomMode::Pipeline,
        description: "신규 아이템 발굴부터 1페이지 PRD, 멀티 모델 심플 웹·앱 구현과 QA 검증까지 한 번에 진행합니다.",
        starter: "실용적인 신규 웹/앱 아이템 1개를 발굴하고, 1페이지 MVP PRD 작성 → 심플 웹/앱 구현 및 자동 테스트 → 실동작 QA 검증 순서로 진행해 주세요.",
        helper_bots: &PRESET_DEEP_DRILL_HELPER,
        member_bots: &PRESET_IDEA_TO_MVP_MEMBERS,
    },
    RoomPresetStarter {
        title: "버그 조사 → 코딩 → 릴리스",
        mode: RoomMode::Pipeline,
        description: "원인 파악부터 수정·QA 검증까지 봇이 순서대로 이어받습니다.",
        starter: "원인을 조사한 뒤 수정 방향과 릴리스 전 확인 사항을 순서대로 정리해 주세요.",
        helper_bots: &[],
        member_bots: &[],
    },
    RoomPresetStarter {
        title: "주간 리뷰",
        mode: RoomMode::Standup,
        description: "참여한 모든 봇이 한 번씩 진행 현황과 막힌 점을 보고합니다.",
        starter: "이번 주 진행한 작업, 막힌 점, 다음 주 우선순위를 각자 한 번씩 공유해 주세요.",
        helper_bots: &[],
        member_bots: &[],
    },
    RoomPresetStarter {
        title: "모바일 QA · 수정 연계",
        mode: RoomMode::Pipeline,
        description: "모바일 QA 결과를 바탕으로 원인 분석과 재검증 순서를 이어갑니다.",
        starter: "모바일 QA 결과를 확인하고 필요한 수정과 재실행 순서를 이어서 정리해 주세요.",
        helper_bots: &[],
        member_bots: &[],
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddBotField {
    #[default]
    Search,
    Name,
    Role,
    LinkUrl,
    TemplateSearch,
    ImportUrl,
    ImportSha256,
    ImportBundleText,
    RoomName,
    RoomStarter,
    Instructions,
    SubagentRole0,
    SubagentRole1,
    SubagentRole2,
}

impl AddBotField {
    const fn index(self) -> usize {
        match self {
            Self::Search => 0,
            Self::Name => 1,
            Self::Role => 2,
            Self::LinkUrl => 3,
            Self::TemplateSearch => 4,
            Self::ImportUrl => 5,
            Self::ImportSha256 => 6,
            Self::ImportBundleText => 7,
            Self::RoomName => 8,
            Self::RoomStarter => 9,
            Self::Instructions => 10,
            Self::SubagentRole0 => 11,
            Self::SubagentRole1 => 12,
            Self::SubagentRole2 => 13,
        }
    }

    pub const fn subagent_role(idx: usize) -> Option<Self> {
        match idx {
            0 => Some(Self::SubagentRole0),
            1 => Some(Self::SubagentRole1),
            2 => Some(Self::SubagentRole2),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ApprovalTier {
    #[default]
    AskEveryTime,
    DraftOnly,
    AllowListed,
    AskDangerousOnly,
}

impl ApprovalTier {
    pub const ALL: [Self; 4] = [
        Self::AskEveryTime,
        Self::DraftOnly,
        Self::AllowListed,
        Self::AskDangerousOnly,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "할 때마다 물어봄",
            Self::DraftOnly => "초안만 만들고 멈춤",
            Self::AllowListed => "정해 둔 것만 알아서",
            Self::AskDangerousOnly => "맡김 — 위험한 것만 물어봄",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::AskEveryTime => "물어보는 상태로",
            Self::DraftOnly => "초안까지",
            Self::AllowListed => "정해 둔 것만",
            Self::AskDangerousOnly => "맡김",
        }
    }

    pub fn autonomy_level(self) -> u8 {
        match self {
            Self::AskEveryTime => 0,
            Self::DraftOnly => 1,
            Self::AllowListed => 2,
            Self::AskDangerousOnly => 3,
        }
    }

    pub fn from_level(level: u8) -> Self {
        Self::ALL
            .get(usize::from(level))
            .copied()
            .unwrap_or(Self::AskDangerousOnly)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BotWriteModeChoice {
    #[default]
    ReadOnly,
    WorkspaceWrite,
}

impl BotWriteModeChoice {
    pub const ALL: [Self; 2] = [Self::ReadOnly, Self::WorkspaceWrite];

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::ReadOnly => "읽기 전용",
            Self::WorkspaceWrite => "작업 폴더 수정",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::ReadOnly => "파일 읽기·분석만 합니다.",
            Self::WorkspaceWrite => {
                "전용 작업 폴더 안에서 파일을 만들고 수정합니다. 프로젝트 저장소 안에서는 읽기 전용입니다."
            }
        }
    }

    pub fn default_for_preset_id(preset_id: &str) -> Self {
        let lower_id = preset_id.trim().to_ascii_lowercase();
        if matches!(lower_id.as_str(), "ui-design" | "coding-lead" | "coding") {
            Self::WorkspaceWrite
        } else {
            Self::ReadOnly
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerBotRunEntry {
    pub title: String,
    pub state_label: String,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerBotMessageEntry {
    pub preview: String,
    pub timestamp_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerBotEntry {
    pub bot_id: String,
    pub slug: String,
    pub name: String,
    pub role: String,
    pub avatar_seed: Option<String>,
    pub origin_template_id: Option<String>,
    pub state: String,
    pub autonomy_level: u8,
    pub exec_host_id: Option<String>,
    pub provider_badge: Option<String>,
    pub active_runs: Vec<PickerBotRunEntry>,
    pub last_message: Option<PickerBotMessageEntry>,
}

impl PickerBotEntry {
    pub fn status_summary(&self) -> String {
        let lower = self.state.trim().to_ascii_lowercase();
        let active_count = self.active_runs.iter().filter(|r| r.running).count();
        if lower == "paused" {
            return "멈춤".to_string();
        }
        if matches!(
            lower.as_str(),
            "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall"
        ) {
            return "확인이 필요합니다".to_string();
        }
        if active_count > 0
            || matches!(
                lower.as_str(),
                "running" | "working" | "thinking" | "browsing" | "delegating"
            )
        {
            let n = active_count.max(1);
            return format!("{n}건 작업 중");
        }
        if let Some(msg) = &self.last_message {
            return format!("준비됨 · {}", msg.timestamp_label);
        }
        "준비됨".to_string()
    }

    pub fn status_tone(&self) -> StatusTone {
        let lower = self.state.trim().to_ascii_lowercase();
        if matches!(lower.as_str(), "paused" | "estopped") {
            return StatusTone::Failed;
        }
        if matches!(
            lower.as_str(),
            "waiting" | "needs_you" | "waiting_approval" | "waiting_human_wall"
        ) {
            return StatusTone::Needs;
        }
        if self.active_runs.iter().any(|r| r.running)
            || matches!(
                lower.as_str(),
                "running" | "working" | "thinking" | "browsing" | "delegating"
            )
        {
            return StatusTone::Running;
        }
        StatusTone::Done
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecHostChoice {
    pub host_id: String,
    pub label: String,
    pub subtitle: String,
    pub available: bool,
    pub blocked_reason: Option<String>,
    pub resolve_hint: Option<String>,
    pub is_default: bool,
}

impl ExecHostChoice {
    pub fn local_default() -> Self {
        Self {
            host_id: "local".to_string(),
            label: "이 Mac".to_string(),
            subtitle: "macOS · 지금 연결됨".to_string(),
            available: true,
            blocked_reason: None,
            resolve_hint: None,
            is_default: true,
        }
    }

    pub fn from_option(opt: &BotExecHostOption) -> Self {
        let is_local = opt.host_id == "local" || opt.kind.eq_ignore_ascii_case("local");
        let label = {
            let trimmed = opt.label.trim();
            if trimmed.is_empty() {
                opt.host_id.trim().to_string()
            } else {
                trimmed.to_string()
            }
        };
        let state = opt.state.trim().to_ascii_lowercase();
        let addr = opt
            .address
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let subtitle = if is_local && state == "ready" {
            "macOS · 지금 연결됨".to_string()
        } else {
            let kind_label = if is_local { "로컬" } else { "원격 기기" };
            let state_label = match state.as_str() {
                "ready" => "연결됨",
                "server_required" => "원격 서버 필요",
                "unreachable" => "연결 불가",
                _ => "상태 확인 필요",
            };
            match addr {
                Some(address) => format!("{kind_label} · {address} · {state_label}"),
                None => format!("{kind_label} · {state_label}"),
            }
        };
        let (blocked_reason, resolve_hint) = if opt.selectable {
            (None, None)
        } else {
            match state.as_str() {
                "server_required" => (
                    Some(
                        "원격 서버가 필요합니다. 지금 이 기기에서는 바로 실행할 수 없습니다."
                            .to_string(),
                    ),
                    Some("원격 기기에서 Nara 서버를 실행하거나 이 Mac을 선택하세요.".to_string()),
                ),
                "unreachable" => (
                    Some("연결할 수 없습니다. 기기와 네트워크 상태를 확인하세요.".to_string()),
                    Some(
                        "원격 기기의 전원·tailnet 연결을 확인한 뒤 모달을 다시 여세요.".to_string(),
                    ),
                ),
                _ => (
                    Some("지금 실행할 수 없는 상태입니다.".to_string()),
                    Some("기기 상태를 확인하거나 이 Mac을 선택하세요.".to_string()),
                ),
            }
        };
        Self {
            host_id: opt.host_id.trim().to_string(),
            label,
            subtitle,
            available: opt.selectable,
            blocked_reason,
            resolve_hint,
            is_default: is_local,
        }
    }
}

fn agent_outcome_hint(desc: &ProviderDescriptorDto) -> String {
    if desc.capabilities.auto_fallback {
        "한도에 걸리면 준비된 다른 프로바이더로 옮깁니다.".to_string()
    } else if !desc.setup_subtitle.trim().is_empty() {
        format!(
            "{} · 기본 워크스페이스 에이전트 런타임으로 실행합니다.",
            desc.setup_subtitle.trim()
        )
    } else {
        "기본 워크스페이스 에이전트 런타임으로 실행합니다.".to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerSelection {
    MyBot(String),
    Template(&'static str),
}

#[derive(Debug, Clone)]
pub struct AddBotModalState {
    pub mode: AddBotModalMode,
    pub active_tab: AddBotTab,
    pub import_state: GalleryImportState,
    pub search_composer: ComposerBuffer,
    pub name_composer: ComposerBuffer,
    pub role_composer: ComposerBuffer,
    pub instructions_composer: ComposerBuffer,
    pub execution_mode: BotExecutionMode,
    pub editing_bot_id: Option<String>,
    pub editing_bot_slug: Option<String>,
    pub editing_bot_origin_template_id: Option<String>,
    pub link_url_composer: ComposerBuffer,
    pub active_field: AddBotField,
    pub selected_category: PickerCategory,
    pub picker_selection: PickerSelection,
    pub existing_bots: Vec<PickerBotEntry>,
    pub link_import_open: bool,
    pub selected_preset: Option<usize>,
    pub selected_template_id: Option<String>,
    pub selected_template_badge_chips: Vec<(String, StatusTone)>,
    pub approval_tier: ApprovalTier,
    pub write_mode: BotWriteModeChoice,
    pub lock_safe_tier: bool,
    pub hosts: Vec<ExecHostChoice>,
    pub hosts_error: Option<String>,
    pub hosts_loaded: bool,
    pub hosts_request_seq: u64,
    pub hosts_connection_cycle: Option<u64>,
    pub selected_host_id: String,
    pub selected_agent_harness: String,
    pub resolve_host_id: Option<String>,
    pub browser_enabled: bool,
    pub browser_interact: bool,
    pub selected_avatar_preset: usize,
    pub custom_avatar_seed: Option<String>,
    pub custom_avatar_preview: Option<Arc<gpui::Image>>,
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub selected_account_id: Option<String>,
    pub registry: ProviderRegistry,
    pub providers: Vec<PickerProvider>,
    pub subagent_mode: SubagentModeChoice,
    pub subagent_max_concurrency: u8,
    pub subagent_failover_on_limit: bool,
    pub subagent_slots: Vec<SubagentSlotDraft>,
    pub refreshing_model_providers: HashSet<String>,
    pub auto_refreshed_model_providers: HashSet<String>,
    pub room_name_composer: ComposerBuffer,
    pub room_starter_composer: ComposerBuffer,
    pub room_mode: RoomMode,
    pub room_member_ids: Vec<String>,
    pub selected_room_preset: Option<usize>,
    pub submitting: bool,
    pub error_message: Option<String>,
}

impl Default for AddBotModalState {
    fn default() -> Self {
        Self {
            mode: AddBotModalMode::Picker,
            active_tab: AddBotTab::Gallery,
            import_state: GalleryImportState::default(),
            search_composer: ComposerBuffer::default(),
            name_composer: ComposerBuffer::default(),
            role_composer: ComposerBuffer::default(),
            instructions_composer: ComposerBuffer::default(),
            execution_mode: BotExecutionMode::default(),
            editing_bot_id: None,
            editing_bot_slug: None,
            editing_bot_origin_template_id: None,
            link_url_composer: ComposerBuffer::default(),
            active_field: AddBotField::Search,
            selected_category: PickerCategory::All,
            picker_selection: PickerSelection::Template(BOT_TEMPLATES[0].id),
            existing_bots: Vec::new(),
            link_import_open: false,
            selected_preset: None,
            selected_template_id: None,
            selected_template_badge_chips: Vec::new(),
            approval_tier: ApprovalTier::AskEveryTime,
            write_mode: BotWriteModeChoice::ReadOnly,
            lock_safe_tier: false,
            hosts: vec![ExecHostChoice::local_default()],
            hosts_error: None,
            hosts_loaded: false,
            hosts_request_seq: 0,
            hosts_connection_cycle: None,
            selected_host_id: "local".to_string(),
            selected_agent_harness: String::new(),
            resolve_host_id: None,
            browser_enabled: false,
            browser_interact: false,
            selected_avatar_preset: 1,
            custom_avatar_seed: None,
            custom_avatar_preview: None,
            accounts: Vec::new(),
            selected_account_id: None,
            registry: ProviderRegistry::default(),
            providers: Vec::new(),
            subagent_mode: SubagentModeChoice::Auto,
            subagent_max_concurrency: 2,
            subagent_failover_on_limit: true,
            subagent_slots: Vec::new(),
            refreshing_model_providers: HashSet::new(),
            auto_refreshed_model_providers: HashSet::new(),
            room_name_composer: ComposerBuffer::default(),
            room_starter_composer: ComposerBuffer::default(),
            room_mode: RoomMode::Pipeline,
            room_member_ids: Vec::new(),
            selected_room_preset: None,
            submitting: false,
            error_message: None,
        }
    }
}

impl AddBotModalState {
    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AddBotField::Search => &self.search_composer,
            AddBotField::Name => &self.name_composer,
            AddBotField::Role => &self.role_composer,
            AddBotField::Instructions => &self.instructions_composer,
            AddBotField::LinkUrl => &self.link_url_composer,
            AddBotField::TemplateSearch => &self.import_state.search_composer,
            AddBotField::ImportUrl => &self.import_state.url_composer,
            AddBotField::ImportSha256 => &self.import_state.sha256_composer,
            AddBotField::ImportBundleText => &self.import_state.bundle_composer,
            AddBotField::RoomName => &self.room_name_composer,
            AddBotField::RoomStarter => &self.room_starter_composer,
            AddBotField::SubagentRole0 => self
                .subagent_slots
                .first()
                .map(|s| &s.role_composer)
                .unwrap_or(&self.role_composer),
            AddBotField::SubagentRole1 => self
                .subagent_slots
                .get(1)
                .map(|s| &s.role_composer)
                .unwrap_or(&self.role_composer),
            AddBotField::SubagentRole2 => self
                .subagent_slots
                .get(2)
                .map(|s| &s.role_composer)
                .unwrap_or(&self.role_composer),
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AddBotField::Search => &mut self.search_composer,
            AddBotField::Name => &mut self.name_composer,
            AddBotField::Role => &mut self.role_composer,
            AddBotField::Instructions => &mut self.instructions_composer,
            AddBotField::LinkUrl => &mut self.link_url_composer,
            AddBotField::TemplateSearch => &mut self.import_state.search_composer,
            AddBotField::ImportUrl => &mut self.import_state.url_composer,
            AddBotField::ImportSha256 => &mut self.import_state.sha256_composer,
            AddBotField::ImportBundleText => &mut self.import_state.bundle_composer,
            AddBotField::RoomName => &mut self.room_name_composer,
            AddBotField::RoomStarter => &mut self.room_starter_composer,
            AddBotField::SubagentRole0 => {
                if let Some(slot) = self.subagent_slots.get_mut(0) {
                    &mut slot.role_composer
                } else {
                    &mut self.role_composer
                }
            }
            AddBotField::SubagentRole1 => {
                if let Some(slot) = self.subagent_slots.get_mut(1) {
                    &mut slot.role_composer
                } else {
                    &mut self.role_composer
                }
            }
            AddBotField::SubagentRole2 => {
                if let Some(slot) = self.subagent_slots.get_mut(2) {
                    &mut slot.role_composer
                } else {
                    &mut self.role_composer
                }
            }
        }
    }

    pub fn set_existing_bots(&mut self, bots: Vec<PickerBotEntry>) {
        self.existing_bots = bots;
        self.ensure_valid_picker_selection();
    }

    pub fn begin_create_options_load(&mut self, request_seq: u64, connection_cycle: Option<u64>) {
        self.hosts_request_seq = request_seq;
        self.hosts_connection_cycle = connection_cycle;
        self.hosts_error = None;
        self.hosts_loaded = false;
    }

    pub fn set_create_options(&mut self, options: &BotCreateOptionsResponse) {
        let mut hosts: Vec<ExecHostChoice> = options
            .hosts
            .iter()
            .filter(|opt| !opt.host_id.trim().is_empty())
            .map(ExecHostChoice::from_option)
            .collect();
        if hosts.is_empty() {
            hosts.push(ExecHostChoice::local_default());
        }
        self.hosts = hosts;
        self.hosts_error = None;
        self.hosts_loaded = true;
        self.ensure_valid_host_selection();
        if let Some(resolving) = &self.resolve_host_id
            && !self
                .hosts
                .iter()
                .any(|h| &h.host_id == resolving && !h.available)
        {
            self.resolve_host_id = None;
        }
    }

    pub fn apply_create_options_result_for(
        &mut self,
        request_seq: u64,
        connection_cycle: u64,
        result: Result<BotCreateOptionsResponse, String>,
    ) -> bool {
        if request_seq != self.hosts_request_seq
            || self.hosts_connection_cycle != Some(connection_cycle)
        {
            return false;
        }
        match result {
            Ok(options) => self.set_create_options(&options),
            Err(err) => {
                self.hosts.clear();
                self.hosts_loaded = false;
                self.hosts_error = Some(err);
                self.resolve_host_id = None;
            }
        }
        true
    }

    fn default_selectable_host_id(&self) -> String {
        self.hosts
            .iter()
            .find(|h| h.is_default && h.available)
            .or_else(|| self.hosts.iter().find(|h| h.available))
            .map(|h| h.host_id.clone())
            .unwrap_or_else(|| "local".to_string())
    }

    fn ensure_valid_host_selection(&mut self) {
        if self
            .hosts
            .iter()
            .any(|h| h.host_id == self.selected_host_id && h.available)
        {
            return;
        }
        self.selected_host_id = self.default_selectable_host_id();
    }

    pub fn filtered_existing_bots(&self) -> Vec<&PickerBotEntry> {
        if !matches!(
            self.selected_category,
            PickerCategory::All | PickerCategory::MyBots
        ) {
            return Vec::new();
        }
        let q = self.search_composer.text().trim().to_lowercase();
        self.existing_bots
            .iter()
            .filter(|bot| {
                q.is_empty()
                    || bot.name.to_lowercase().contains(&q)
                    || bot.role.to_lowercase().contains(&q)
            })
            .collect()
    }

    pub fn filtered_templates(&self) -> Vec<&'static BotTemplateItem> {
        if self.selected_category == PickerCategory::MyBots {
            return Vec::new();
        }
        let q = self.search_composer.text().trim().to_lowercase();
        BOT_TEMPLATES
            .iter()
            .filter(|tpl| {
                if self.selected_category != PickerCategory::All
                    && tpl.category != self.selected_category
                {
                    return false;
                }
                q.is_empty()
                    || tpl.title.to_lowercase().contains(&q)
                    || tpl.role.to_lowercase().contains(&q)
                    || tpl.summary.to_lowercase().contains(&q)
                    || tpl.category.label().to_lowercase().contains(&q)
                    || tpl
                        .aliases
                        .iter()
                        .any(|alias| alias.to_lowercase().contains(&q))
            })
            .collect()
    }

    pub fn matching_existing_bot(&self, tpl: &BotTemplateItem) -> Option<&PickerBotEntry> {
        let tpl_title_norm = normalize_match_key(tpl.title);
        self.existing_bots.iter().find(|bot| {
            if let Some(origin) = bot.origin_template_id.as_deref() {
                let origin_norm = origin.trim();
                if origin_norm == tpl.id || tpl.aliases.contains(&origin_norm) {
                    return true;
                }
            }
            normalize_match_key(&bot.name) == tpl_title_norm
        })
    }

    pub fn ensure_valid_picker_selection(&mut self) {
        let bots = self.filtered_existing_bots();
        let templates = self.filtered_templates();
        match &self.picker_selection {
            PickerSelection::MyBot(id) if bots.iter().any(|b| &b.bot_id == id) => return,
            PickerSelection::Template(id) if templates.iter().any(|t| t.id == *id) => return,
            _ => {}
        }
        if let Some(first_bot) = bots.first() {
            self.picker_selection = PickerSelection::MyBot(first_bot.bot_id.clone());
        } else if let Some(first_tpl) = templates.first() {
            self.picker_selection = PickerSelection::Template(first_tpl.id);
        }
    }

    pub fn open_blank_form(&mut self) {
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        self.editing_bot_id = None;
        self.editing_bot_slug = None;
        self.editing_bot_origin_template_id = None;
        self.selected_preset = None;
        self.selected_template_id = None;
        self.selected_template_badge_chips.clear();
        self.name_composer.clear();
        self.instructions_composer.clear();
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.write_mode = BotWriteModeChoice::ReadOnly;
        self.lock_safe_tier = false;
        self.link_import_open = false;
        self.reset_subagent_defaults();
        self.error_message = None;
    }

    pub fn apply_template(&mut self, tpl: &BotTemplateItem) {
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        self.selected_preset = None;
        self.selected_template_id = Some(tpl.id.to_string());
        let prefill_name = next_available_display_name(tpl.title, &self.existing_bots);
        self.name_composer.clear();
        self.name_composer
            .replace_text_in_range(None, &prefill_name);
        self.instructions_composer.clear();
        if !tpl.default_instructions.is_empty() {
            self.instructions_composer
                .replace_text_in_range(None, tpl.default_instructions);
            self.instructions_composer.set_cursor_utf8(0);
        }
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(None, tpl.role);
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.write_mode = BotWriteModeChoice::ReadOnly;
        self.lock_safe_tier = true;
        self.link_import_open = false;
        self.reset_subagent_defaults();
        self.error_message = None;

        let mut chips = Vec::new();
        let included_count = tpl
            .bundle_items
            .iter()
            .filter(|i| i.status == BundleItemStatus::Included)
            .count();
        if included_count > 0 {
            chips.push((format!("스킬·규칙 {included_count}개"), StatusTone::Idle));
        }
        let off_count = tpl
            .bundle_items
            .iter()
            .filter(|i| i.status == BundleItemStatus::StartsOff)
            .count();
        if off_count > 0 {
            chips.push((
                format!("자동화 {off_count}개 · 꺼진 채로"),
                StatusTone::Idle,
            ));
        }
        for item in tpl.bundle_items {
            if item.status == BundleItemStatus::NotConnected {
                chips.push((format!("{} 연결 필요", item.title), StatusTone::Needs));
            }
        }
        self.selected_template_badge_chips = chips;
    }

    pub fn clone_from_bot(&mut self, bot: &PickerBotEntry) {
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        self.selected_preset = None;
        self.selected_template_id = bot.origin_template_id.clone();
        self.selected_template_badge_chips.clear();
        let prefill_name =
            next_available_display_name(&format!("{} 사본", bot.name), &self.existing_bots);
        self.name_composer.clear();
        self.name_composer
            .replace_text_in_range(None, &prefill_name);
        self.instructions_composer.clear();
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(None, &bot.role);
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.write_mode = BotWriteModeChoice::ReadOnly;
        self.lock_safe_tier = false;
        self.link_import_open = false;
        self.error_message = None;
    }

    pub fn apply_link_url(&mut self) -> Result<(), String> {
        self.link_url_composer.unmark_text();
        let raw = self.link_url_composer.text().trim().to_string();
        if raw.is_empty() {
            return Err("가져올 HTTPS 링크 주소를 입력해 주세요.".to_string());
        }
        if !raw.starts_with("https://") {
            return Err("보안을 위해 https:// 주소만 가져올 수 있습니다.".to_string());
        }
        self.mode = AddBotModalMode::ImportPack;
        self.active_tab = AddBotTab::Import;
        self.active_field = AddBotField::ImportUrl;
        self.import_state.import_mode = ImportInputMode::Link;
        self.import_state.url_composer.clear();
        self.import_state
            .url_composer
            .replace_text_in_range(None, &raw);
        self.import_state.active_preview = None;
        self.import_state.selected_agent_slug = None;
        self.import_state.error_message = None;
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.write_mode = BotWriteModeChoice::ReadOnly;
        self.lock_safe_tier = true;
        self.link_import_open = false;
        self.error_message = None;
        Ok(())
    }

    pub fn apply_preset(&mut self, idx: usize) {
        let Some(preset) = BOT_QUICK_PRESETS.get(idx) else {
            return;
        };
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        self.selected_preset = Some(idx);
        self.selected_template_id = Some(preset.slug_base.to_string());
        self.selected_template_badge_chips.clear();
        let prefill_name = next_available_display_name(preset.display_name, &self.existing_bots);
        self.name_composer.clear();
        self.name_composer
            .replace_text_in_range(None, &prefill_name);
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(None, preset.role);
        self.instructions_composer.clear();
        self.instructions_composer
            .replace_text_in_range(None, preset.default_instructions);
        self.instructions_composer.set_cursor_utf8(0);
        self.execution_mode = BotExecutionMode::from_wire(Some(preset.execution_mode));
        self.write_mode = BotWriteModeChoice::default_for_preset_id(preset.slug_base);
        self.lock_safe_tier = false;
        self.reset_subagent_defaults();
        self.error_message = None;
    }

    pub fn reset(&mut self) {
        self.mode = AddBotModalMode::Picker;
        self.active_tab = AddBotTab::Gallery;
        self.import_state.reset();
        self.editing_bot_id = None;
        self.editing_bot_slug = None;
        self.editing_bot_origin_template_id = None;
        self.search_composer.clear();
        self.name_composer.clear();
        self.instructions_composer.clear();
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.link_url_composer.clear();
        self.active_field = AddBotField::Search;
        self.selected_category = PickerCategory::All;
        self.link_import_open = false;
        self.selected_preset = None;
        self.selected_template_id = None;
        self.selected_template_badge_chips.clear();
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.write_mode = BotWriteModeChoice::ReadOnly;
        self.lock_safe_tier = false;
        self.hosts_error = None;
        self.selected_host_id = self.default_selectable_host_id();
        self.selected_agent_harness = self
            .registry
            .ids()
            .first()
            .map(|id| (*id).to_string())
            .unwrap_or_default();
        self.resolve_host_id = None;
        self.browser_enabled = false;
        self.browser_interact = false;
        self.selected_avatar_preset = 1;
        self.custom_avatar_seed = None;
        self.custom_avatar_preview = None;
        self.selected_account_id = None;
        self.reset_subagent_defaults();
        self.room_name_composer.clear();
        self.room_starter_composer.clear();
        self.room_mode = RoomMode::Pipeline;
        self.room_member_ids.clear();
        self.selected_room_preset = None;
        self.submitting = false;
        self.error_message = None;
        self.ensure_valid_picker_selection();
    }

    fn is_room_eligible_picker_bot(bot: &PickerBotEntry) -> bool {
        let state = bot.state.trim().to_ascii_lowercase();
        if matches!(state.as_str(), "archived" | "estopped") {
            return false;
        }
        let s = bot.slug.trim().to_ascii_lowercase();
        let r = bot.role.trim().to_ascii_lowercase();
        !(matches!(s.as_str(), "scheduler" | "schedule" | "cron")
            || s.starts_with("schedule-")
            || s.starts_with("scheduler-")
            || s.starts_with("routine-")
            || s.starts_with("cron-")
            || s.starts_with("daily-watch")
            || s.starts_with("repo-watch")
            || s.starts_with("competitor-watch")
            || matches!(r.as_str(), "schedule_only" | "routine_only")
            || r.contains("스케줄 전용")
            || r.contains("예약 실행 전용")
            || r.contains("자동 감시 전용"))
    }

    pub fn open_create_room(&mut self) {
        self.mode = AddBotModalMode::CreateRoom;
        self.active_field = AddBotField::RoomName;
        self.selected_room_preset = None;
        self.error_message = None;
        if self.room_member_ids.is_empty() {
            self.room_member_ids = self
                .existing_bots
                .iter()
                .filter(|b| Self::is_room_eligible_picker_bot(b))
                .take(2)
                .map(|b| b.bot_id.clone())
                .collect();
        }
    }

    pub fn apply_room_preset(&mut self, idx: usize) {
        let Some(preset) = ROOM_PRESET_STARTERS.get(idx) else {
            return;
        };
        self.selected_room_preset = Some(idx);
        self.room_mode = preset.mode.clone();
        self.room_name_composer.clear();
        self.room_name_composer
            .replace_text_in_range(None, preset.title);
        self.room_starter_composer.clear();
        self.room_starter_composer
            .replace_text_in_range(None, preset.starter);
        self.error_message = None;
    }

    pub fn active_team_preset(&self) -> Option<&'static RoomPresetStarter> {
        self.selected_room_preset
            .and_then(|idx| ROOM_PRESET_STARTERS.get(idx))
            .filter(|preset| preset.is_team_preset())
    }

    pub fn has_existing_bot_for_preset(&self, display_name: &str) -> bool {
        match_existing_bot_id(
            self.existing_bots
                .iter()
                .map(|bot| (bot.bot_id.as_str(), bot.name.as_str(), bot.state.as_str())),
            display_name,
        )
        .is_some()
    }

    pub fn toggle_room_member(&mut self, bot_id: &str) {
        if self.active_team_preset().is_some() {
            self.selected_room_preset = None;
        }
        if let Some(pos) = self.room_member_ids.iter().position(|id| id == bot_id) {
            self.room_member_ids.remove(pos);
        } else {
            self.room_member_ids.push(bot_id.to_string());
        }
        self.error_message = None;
    }

    pub fn build_room_provision_plan(&mut self) -> Result<PresetRoomProvisionPlan, String> {
        let Some(preset) = self.active_team_preset() else {
            return Err("자동 구성할 팀 워크플로 프리셋을 선택해 주세요.".to_string());
        };
        self.room_name_composer.unmark_text();
        self.room_starter_composer.unmark_text();
        let room_name = self.room_name_composer.text().trim().to_string();
        if room_name.is_empty() {
            return Err("그룹 대화 이름을 입력해 주세요.".to_string());
        }
        let mode = self.room_mode.clone();
        let starter = self.room_starter_composer.text().trim();
        let starter_prompt = (!starter.is_empty()).then(|| starter.to_string());
        let max_hops = match &mode {
            RoomMode::Pipeline => Some(6),
            RoomMode::Coordinator => Some(4),
            _ => None,
        };
        let helper_bots: Option<Vec<PresetBotSpec>> = preset
            .helper_bots
            .iter()
            .enumerate()
            .map(|(ix, bot)| bot.to_spec(&self.registry, ix + 1))
            .collect();
        let member_offset = preset.helper_bots.len() + 1;
        let member_bots: Option<Vec<PresetBotSpec>> = preset
            .member_bots
            .iter()
            .enumerate()
            .map(|(ix, bot)| bot.to_spec(&self.registry, member_offset + ix))
            .collect();
        let (Some(helper_bots), Some(member_bots)) = (helper_bots, member_bots) else {
            return Err(
                "등록된 프로바이더가 없어 프리셋 봇을 생성할 수 없습니다. 서버 연결 후 다시 확인해 주세요."
                    .to_string(),
            );
        };
        Ok(PresetRoomProvisionPlan {
            room_name,
            mode,
            max_hops,
            starter_prompt,
            helper_bots,
            member_bots,
        })
    }

    pub fn build_room_request(&mut self) -> Result<CreateRoomRequest, String> {
        self.room_name_composer.unmark_text();
        self.room_starter_composer.unmark_text();
        let name = self.room_name_composer.text().trim().to_string();
        if name.is_empty() {
            return Err("그룹 대화 이름을 입력해 주세요.".to_string());
        }
        if self.room_member_ids.is_empty() {
            return Err("참여할 봇을 최소 1개 이상 선택해 주세요.".to_string());
        }
        let mode = self.room_mode.clone();
        let starter = self.room_starter_composer.text().trim();
        let starter_prompt = (!starter.is_empty()).then(|| starter.to_string());
        let coordinator_bot_id = self.room_member_ids.first().cloned();
        let max_hops = match &mode {
            RoomMode::Pipeline => Some(6),
            RoomMode::Coordinator => Some(4),
            _ => None,
        };
        Ok(CreateRoomRequest {
            room_id: None,
            name,
            mode: mode.as_str().to_string(),
            coordinator_bot_id,
            member_bot_ids: self.room_member_ids.clone(),
            max_hops,
            starter_prompt,
        })
    }

    fn select_avatar_preset(&mut self, idx: usize) {
        if self.submitting || idx >= PRESET_COUNT {
            return;
        }
        self.selected_avatar_preset = idx;
        self.custom_avatar_seed = None;
        self.custom_avatar_preview = None;
        self.error_message = None;
    }

    pub fn effective_avatar_seed(&self) -> String {
        self.custom_avatar_seed
            .clone()
            .unwrap_or_else(|| format!("preset:{}", self.selected_avatar_preset % PRESET_COUNT))
    }

    pub fn sync_accounts(&mut self, accounts: Vec<ProviderAccountWithStatus>) {
        self.accounts = accounts;
        let harness = self.selected_agent_harness.trim().to_string();
        if let Some(aid) = &self.selected_account_id
            && !self.accounts.iter().any(|a| {
                a.account.enabled
                    && a.account.archived_at.is_none()
                    && &a.account.id == aid
                    && (harness.is_empty()
                        || provider_kind_matches_harness(
                            &self.registry,
                            &a.account.provider_kind,
                            &harness,
                        ))
            })
        {
            self.selected_account_id = None;
        }
        for slot in &mut self.subagent_slots {
            if let Some(aid) = &slot.account_id
                && !self.accounts.iter().any(|a| {
                    a.account.enabled
                        && a.account.archived_at.is_none()
                        && &a.account.id == aid
                        && provider_kind_matches_harness(
                            &self.registry,
                            &a.account.provider_kind,
                            &slot.harness,
                        )
                })
            {
                slot.account_id = None;
            }
        }
    }

    fn synthesize_providers_from_registry(registry: &ProviderRegistry) -> Vec<PickerProvider> {
        registry
            .descriptors()
            .iter()
            .map(|desc| PickerProvider {
                id: desc.id.clone(),
                display_name: if desc.display_name.trim().is_empty() {
                    desc.id.clone()
                } else {
                    desc.display_name.clone()
                },
                supports_effort: desc.capabilities.reasoning_effort,
                discovery_status: None,
                discovery_error: None,
                models: Vec::new(),
            })
            .collect()
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        if self.registry.is_empty() {
            self.providers.clear();
            self.selected_agent_harness.clear();
            return;
        }
        if self.providers.is_empty() {
            self.providers = Self::synthesize_providers_from_registry(&self.registry);
        }
        if self.selected_agent_harness.trim().is_empty()
            || self
                .registry
                .resolve(&self.selected_agent_harness)
                .is_none()
        {
            self.selected_agent_harness = self
                .registry
                .ids()
                .first()
                .map(|id| (*id).to_string())
                .unwrap_or_default();
        }
    }

    #[allow(dead_code)]
    pub fn set_providers(&mut self, providers: Vec<PickerProvider>) -> bool {
        let next = if providers.is_empty() && !self.registry.is_empty() {
            Self::synthesize_providers_from_registry(&self.registry)
        } else {
            providers
        };
        let changed = self.providers != next;
        if changed {
            self.providers = next;
        }
        let before = self.refreshing_model_providers.len();
        let registry = self.registry.clone();
        self.refreshing_model_providers.retain(|pid| {
            self.providers
                .iter()
                .find(|p| normalize_subagent_harness(&registry, &p.id) == *pid)
                .is_some_and(|p| {
                    p.models.is_empty()
                        && !matches!(p.discovery_status.as_deref(), Some("live" | "failed"))
                })
        });
        changed || self.refreshing_model_providers.len() != before
    }

    pub fn begin_subagent_model_refresh(
        &mut self,
        provider_id: &str,
        force: bool,
    ) -> Option<String> {
        let canonical = normalize_subagent_harness(&self.registry, provider_id);
        if canonical.is_empty() {
            return None;
        }
        if self.refreshing_model_providers.contains(&canonical) {
            return None;
        }
        if !force && self.auto_refreshed_model_providers.contains(&canonical) {
            return None;
        }
        self.auto_refreshed_model_providers
            .insert(canonical.clone());
        self.refreshing_model_providers.insert(canonical.clone());
        Some(canonical)
    }

    pub fn is_subagent_provider_refreshing(&self, harness: &str) -> bool {
        let canonical = normalize_subagent_harness(&self.registry, harness);
        self.refreshing_model_providers.contains(&canonical)
    }

    pub fn reset_subagent_defaults(&mut self) {
        self.subagent_mode = SubagentModeChoice::Auto;
        self.subagent_max_concurrency = 2;
        self.subagent_failover_on_limit = true;
        self.subagent_slots.clear();
        self.refreshing_model_providers.clear();
        self.auto_refreshed_model_providers.clear();
        if matches!(
            self.active_field,
            AddBotField::SubagentRole0 | AddBotField::SubagentRole1 | AddBotField::SubagentRole2
        ) {
            self.active_field = AddBotField::Name;
        }
    }

    pub fn effective_subagent_providers(&self) -> &[PickerProvider] {
        &self.providers
    }

    pub fn subagent_provider(&self, harness: &str) -> Option<&PickerProvider> {
        let needle = normalize_subagent_harness(&self.registry, harness);
        self.providers
            .iter()
            .find(|p| normalize_subagent_harness(&self.registry, &p.id) == needle)
    }

    pub fn subagent_provider_supports_effort(&self, harness: &str) -> bool {
        if let Some(provider) = self.subagent_provider(harness) {
            return provider.supports_effort;
        }
        if let Some(desc) = self.registry.resolve(harness) {
            return desc.capabilities.reasoning_effort;
        }
        true
    }

    pub fn models_for_subagent_provider(&self, harness: &str) -> Vec<PickerModelOption> {
        self.subagent_provider(harness)
            .map(|p| p.models.clone())
            .unwrap_or_default()
    }

    pub fn effort_choices_for_subagent_slot(
        &self,
        harness: &str,
        model: Option<&str>,
    ) -> Vec<(Option<String>, String)> {
        if !self.subagent_provider_supports_effort(harness) {
            return Vec::new();
        }
        let models = self.models_for_subagent_provider(harness);
        if let Some(target) = model.map(str::trim).filter(|s| !s.is_empty())
            && let Some(matched) = models
                .iter()
                .find(|m| m.id == target || m.resolved_id.as_deref() == Some(target))
        {
            if matched.efforts.is_empty() {
                return Vec::new();
            }
            let mut out = Vec::with_capacity(matched.efforts.len() + 1);
            out.push((None, "기본".to_string()));
            for effort in &matched.efforts {
                out.push((Some(effort.clone()), effort_label_ko(effort)));
            }
            return out;
        }
        if let Some(default_model) = models
            .iter()
            .find(|m| m.is_default && !m.efforts.is_empty())
            .or_else(|| models.iter().find(|m| !m.efforts.is_empty()))
        {
            let mut out = Vec::with_capacity(default_model.efforts.len() + 1);
            out.push((None, "기본".to_string()));
            for effort in &default_model.efforts {
                out.push((Some(effort.clone()), effort_label_ko(effort)));
            }
            return out;
        }
        SUBAGENT_EFFORT_CHOICES
            .iter()
            .map(|choice| (choice.wire.map(str::to_string), choice.label.to_string()))
            .collect()
    }

    fn sanitize_subagent_effort(
        &self,
        harness: &str,
        model: Option<&str>,
        effort: Option<String>,
    ) -> Option<String> {
        let requested = effort
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)?;
        let choices = self.effort_choices_for_subagent_slot(harness, model);
        if choices
            .iter()
            .any(|(wire, _)| wire.as_deref() == Some(requested.as_str()))
        {
            Some(requested)
        } else {
            None
        }
    }

    pub fn pending_model_refresh_provider_id(&self, harness: &str) -> Option<String> {
        let prov = self.subagent_provider(harness)?;
        if !prov.models.is_empty() {
            return None;
        }
        if prov.discovery_status.as_deref() == Some("failed") {
            return None;
        }
        let is_manual_refresh = self
            .registry
            .resolve(&prov.id)
            .is_some_and(|desc| desc.model_refresh == desk_protocol::ModelRefreshDto::Manual);
        if prov.discovery_status.as_deref() == Some("pending") || is_manual_refresh {
            Some(prov.id.clone())
        } else {
            None
        }
    }

    pub fn subagent_models_status_notice(&self, harness: &str, refreshing: bool) -> Option<String> {
        if !self.models_for_subagent_provider(harness).is_empty() {
            return None;
        }
        if refreshing {
            return Some("모델 목록을 불러오는 중...".to_string());
        }
        if let Some(prov) = self.subagent_provider(harness) {
            if prov.discovery_status.as_deref() == Some("failed") {
                return Some(prov.discovery_error.clone().unwrap_or_else(|| {
                    "모델 목록을 불러오지 못했습니다. '모델 새로고침'을 눌러 주세요.".to_string()
                }));
            }
            if prov.discovery_status.as_deref() == Some("pending") {
                return Some(
                    "모델 목록이 아직 로드되지 않았습니다. '모델 새로고침'을 눌러 주세요."
                        .to_string(),
                );
            }
            if let Some(err) = &prov.discovery_error {
                return Some(err.clone());
            }
        }
        Some("사용 가능한 모델 목록이 없습니다. '모델 새로고침'을 눌러 주세요.".to_string())
    }

    pub fn default_model_for_subagent_provider(&self, harness: &str) -> Option<String> {
        let models = self.models_for_subagent_provider(harness);
        models
            .iter()
            .find(|m| m.is_default)
            .or_else(|| models.first())
            .map(|m| m.id.clone())
    }

    pub fn accounts_for_subagent_provider(&self, harness: &str) -> Vec<&ProviderAccountWithStatus> {
        self.accounts
            .iter()
            .filter(|a| {
                a.account.enabled
                    && a.account.archived_at.is_none()
                    && provider_kind_matches_harness(
                        &self.registry,
                        &a.account.provider_kind,
                        harness,
                    )
            })
            .collect()
    }

    pub fn set_subagent_mode(&mut self, mode: SubagentModeChoice) {
        self.subagent_mode = mode;
        if mode == SubagentModeChoice::Manual && self.subagent_slots.is_empty() {
            self.add_subagent_slot();
        }
        self.error_message = None;
    }

    pub fn add_subagent_slot(&mut self) {
        if self.subagent_slots.len() >= MAX_SUBAGENT_SLOTS {
            return;
        }
        let providers = self.effective_subagent_providers();
        if providers.is_empty() {
            self.error_message =
                Some("등록된 프로바이더가 없어 서브 에이전트를 추가할 수 없습니다.".to_string());
            return;
        }
        let next_ix = self.subagent_slots.len();
        let Some(prov) = providers.get(next_ix % providers.len()) else {
            return;
        };
        let harness = prov.id.clone();
        let default_model = self.default_model_for_subagent_provider(&harness);
        self.subagent_slots
            .push(SubagentSlotDraft::with_harness(harness, default_model));
        self.error_message = None;
    }

    pub fn remove_subagent_slot(&mut self, idx: usize) {
        if idx >= self.subagent_slots.len() {
            return;
        }
        self.subagent_slots.remove(idx);
        if matches!(
            self.active_field,
            AddBotField::SubagentRole0 | AddBotField::SubagentRole1 | AddBotField::SubagentRole2
        ) {
            self.active_field = AddBotField::Name;
        }
        self.error_message = None;
    }

    pub fn set_subagent_slot_harness(&mut self, idx: usize, harness: &str) {
        let default_model = self.default_model_for_subagent_provider(harness);
        let accounts = self.accounts_for_subagent_provider(harness);
        let keep_account = self
            .subagent_slots
            .get(idx)
            .and_then(|s| s.account_id.as_ref())
            .is_some_and(|aid| accounts.iter().any(|a| &a.account.id == aid));
        if let Some(slot) = self.subagent_slots.get_mut(idx) {
            slot.harness = harness.to_string();
            slot.model = default_model;
            slot.effort = None;
            if !keep_account {
                slot.account_id = None;
            }
        }
    }

    pub fn set_subagent_slot_model(&mut self, idx: usize, model: Option<String>) {
        let Some(harness) = self.subagent_slots.get(idx).map(|s| s.harness.clone()) else {
            return;
        };
        let current_effort = self.subagent_slots.get(idx).and_then(|s| s.effort.clone());
        let next_effort = self.sanitize_subagent_effort(&harness, model.as_deref(), current_effort);
        if let Some(slot) = self.subagent_slots.get_mut(idx) {
            slot.model = model;
            slot.effort = next_effort;
        }
    }

    pub fn set_subagent_slot_effort(&mut self, idx: usize, effort: Option<String>) {
        let Some((harness, model)) = self
            .subagent_slots
            .get(idx)
            .map(|s| (s.harness.clone(), s.model.clone()))
        else {
            return;
        };
        let sanitized = self.sanitize_subagent_effort(&harness, model.as_deref(), effort);
        if let Some(slot) = self.subagent_slots.get_mut(idx) {
            slot.effort = sanitized;
        }
    }

    #[allow(dead_code)]
    pub fn set_subagent_slot_account(&mut self, idx: usize, account_id: Option<String>) {
        if let Some(slot) = self.subagent_slots.get_mut(idx) {
            slot.account_id = account_id;
        }
    }

    pub fn cycle_subagent_slot_account(&mut self, idx: usize) {
        let Some(harness) = self.subagent_slots.get(idx).map(|s| s.harness.clone()) else {
            return;
        };
        let active_ids: Vec<String> = self
            .accounts_for_subagent_provider(&harness)
            .into_iter()
            .map(|a| a.account.id.clone())
            .collect();
        if let Some(slot) = self.subagent_slots.get_mut(idx) {
            if active_ids.is_empty() {
                slot.account_id = None;
                return;
            }
            match &slot.account_id {
                None => slot.account_id = Some(active_ids[0].clone()),
                Some(cur) => {
                    let pos = active_ids.iter().position(|id| id == cur);
                    slot.account_id = pos.and_then(|i| active_ids.get(i + 1).cloned());
                }
            }
        }
    }

    pub fn subagent_slot_account_label(&self, slot: &SubagentSlotDraft) -> String {
        slot.account_id
            .as_deref()
            .and_then(|aid| {
                self.accounts
                    .iter()
                    .find(|a| a.account.id == aid)
                    .map(|a| a.account.label.clone())
            })
            .unwrap_or_else(|| "자동 선택".to_string())
    }

    #[allow(dead_code)]
    pub fn hydrate_subagent_config(&mut self, config: Option<&BotSubagentConfig>) {
        let Some(cfg) = config else {
            self.reset_subagent_defaults();
            return;
        };
        self.subagent_mode = SubagentModeChoice::from_wire(&cfg.mode);
        self.subagent_max_concurrency = cfg.max_concurrency.clamp(1, 3);
        self.subagent_failover_on_limit = cfg.failover_on_limit;
        self.subagent_slots = cfg
            .sub_agents
            .iter()
            .take(MAX_SUBAGENT_SLOTS)
            .map(|spec| {
                let mut role_composer = ComposerBuffer::default();
                if let Some(role) = spec
                    .role
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    role_composer.replace_text_in_range(None, role);
                }
                let effort = if self.subagent_provider_supports_effort(&spec.harness) {
                    spec.effort
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                } else {
                    None
                };
                SubagentSlotDraft {
                    harness: spec.harness.clone(),
                    model: spec.model.clone(),
                    effort,
                    account_id: spec.account_id.clone(),
                    role_composer,
                }
            })
            .collect();
    }

    pub fn set_editing_bot_identity(
        &mut self,
        slug: Option<String>,
        origin_template_id: Option<String>,
        display_name: Option<&str>,
    ) {
        self.editing_bot_slug = slug
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        self.editing_bot_origin_template_id = origin_template_id
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        if let Some(name) = display_name
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            self.name_composer.clear();
            self.name_composer.replace_text_in_range(None, name);
        }
    }

    pub fn latest_template_instructions_for_editing_bot(&self) -> Option<&'static str> {
        let matched_existing = self
            .editing_bot_id
            .as_deref()
            .and_then(|id| self.existing_bots.iter().find(|bot| bot.bot_id == id));
        let slug = self
            .editing_bot_slug
            .as_deref()
            .or_else(|| matched_existing.map(|bot| bot.slug.as_str()))
            .unwrap_or_default();
        let origin_template_id = self
            .editing_bot_origin_template_id
            .as_deref()
            .or_else(|| matched_existing.and_then(|bot| bot.origin_template_id.as_deref()));
        let composer_name = self.name_composer.text().trim();
        let display_name = if !composer_name.is_empty() {
            composer_name
        } else {
            matched_existing
                .map(|bot| bot.name.as_str())
                .unwrap_or_default()
        };
        resolve_latest_template_instructions(slug, origin_template_id, display_name)
    }

    pub fn pending_latest_template_instructions(&self) -> Option<&'static str> {
        let latest = self.latest_template_instructions_for_editing_bot()?;
        let current = self.instructions_composer.text().trim();
        (current != latest.trim()).then_some(latest)
    }

    pub fn apply_latest_template_instructions(&mut self) -> bool {
        let Some(latest) = self.pending_latest_template_instructions() else {
            return false;
        };
        self.instructions_composer.unmark_text();
        self.instructions_composer.clear();
        self.instructions_composer
            .replace_text_in_range(None, latest);
        self.instructions_composer.set_cursor_utf8(0);
        self.error_message = None;
        true
    }

    #[allow(dead_code)]
    pub fn hydrate_for_edit(
        &mut self,
        bot_id: String,
        display_name: &str,
        role: &str,
        instructions: Option<&str>,
        agent_harness: Option<&str>,
        subagent_config: Option<&BotSubagentConfig>,
    ) {
        self.reset();
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        let existing_identity = self
            .existing_bots
            .iter()
            .find(|bot| bot.bot_id == bot_id)
            .map(|bot| (bot.slug.clone(), bot.origin_template_id.clone()));
        self.editing_bot_id = Some(bot_id);
        if let Some((slug, origin_template_id)) = existing_identity {
            self.set_editing_bot_identity(Some(slug), origin_template_id, None);
        }
        self.name_composer
            .replace_text_in_range(None, display_name.trim());
        self.role_composer.replace_text_in_range(None, role.trim());
        if let Some(inst) = instructions.map(str::trim).filter(|s| !s.is_empty()) {
            self.instructions_composer.replace_text_in_range(None, inst);
            self.instructions_composer.set_cursor_utf8(0);
        }
        if let Some(harness) = agent_harness.map(str::trim).filter(|s| !s.is_empty()) {
            self.selected_agent_harness = harness.to_string();
        }
        self.hydrate_subagent_config(subagent_config);
    }

    pub fn build_subagent_config(&mut self) -> BotSubagentConfig {
        let mut sub_agents = Vec::new();
        let slot_count = self.subagent_slots.len().min(MAX_SUBAGENT_SLOTS);
        for idx in 0..slot_count {
            let (harness, model, raw_effort, account_id, role) = {
                let slot = &mut self.subagent_slots[idx];
                slot.role_composer.unmark_text();
                let role_text = slot.role_composer.text().trim();
                let role = (!role_text.is_empty()).then(|| role_text.to_string());
                (
                    slot.harness.clone(),
                    slot.model.clone(),
                    slot.effort.clone(),
                    slot.account_id.clone(),
                    role,
                )
            };
            let effort = if self.subagent_provider_supports_effort(&harness) {
                raw_effort
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            } else {
                None
            };
            let spec = BotSubagentSpec {
                harness,
                model,
                effort,
                account_id,
                role,
            };
            if let Some(clean) = spec.normalized() {
                sub_agents.push(clean);
            }
        }
        BotSubagentConfig {
            mode: self.subagent_mode.as_str().to_string(),
            max_concurrency: self.subagent_max_concurrency.clamp(1, 3),
            failover_on_limit: self.subagent_failover_on_limit,
            sub_agents,
        }
    }

    pub fn build_patch_request(&mut self) -> Result<BotPatchRequest, String> {
        self.name_composer.unmark_text();
        self.role_composer.unmark_text();
        self.instructions_composer.unmark_text();
        let display_name = self.name_composer.text().trim().to_string();
        if display_name.is_empty() {
            return Err("봇 이름을 입력해 주세요.".to_string());
        }
        if self.subagent_mode == SubagentModeChoice::Manual && self.subagent_slots.is_empty() {
            return Err("직접 지정 모드에서는 서브 에이전트를 1개 이상 추가해 주세요.".to_string());
        }
        let role_raw = self.role_composer.text().trim();
        let role = if role_raw.is_empty() {
            DEFAULT_BOT_ROLE.to_string()
        } else {
            role_raw.to_string()
        };
        let subagent_config = self.build_subagent_config();
        Ok(BotPatchRequest {
            display_name: Some(display_name),
            role: Some(role),
            instructions_md: Some(self.instructions_composer.text().to_string()),
            execution_mode: Some(self.execution_mode.as_str().to_string()),
            agent_harness: (!self.selected_agent_harness.trim().is_empty())
                .then(|| Some(self.selected_agent_harness.clone())),
            subagent_config: Some(subagent_config),
            ..Default::default()
        })
    }

    pub fn cycle_account(&mut self) {
        let harness = self.selected_agent_harness.trim().to_string();
        let active: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| {
                a.account.enabled
                    && a.account.archived_at.is_none()
                    && (harness.is_empty()
                        || provider_kind_matches_harness(
                            &self.registry,
                            &a.account.provider_kind,
                            &harness,
                        ))
            })
            .map(|a| a.account.id.clone())
            .collect();
        if active.is_empty() {
            self.selected_account_id = None;
            return;
        }
        match &self.selected_account_id {
            None => self.selected_account_id = Some(active[0].clone()),
            Some(cur) => {
                let pos = active.iter().position(|id| id == cur);
                self.selected_account_id = pos.and_then(|i| active.get(i + 1).cloned());
            }
        }
    }

    pub fn selected_account_label(&self) -> String {
        self.selected_account_id
            .as_deref()
            .and_then(|aid| {
                self.accounts
                    .iter()
                    .find(|a| a.account.id == aid)
                    .map(|a| a.account.label.clone())
            })
            .unwrap_or_else(|| "기본 자동 전환 체인".to_string())
    }

    pub fn build_request(&mut self) -> Result<CreateBotRequest, String> {
        self.name_composer.unmark_text();
        self.role_composer.unmark_text();
        self.instructions_composer.unmark_text();
        let raw_display_name = self.name_composer.text().trim().to_string();
        if raw_display_name.is_empty() {
            return Err("봇 이름을 입력해 주세요.".to_string());
        }
        let display_name = next_available_display_name(&raw_display_name, &self.existing_bots);
        let role_raw = self.role_composer.text().trim();
        let role = if role_raw.is_empty() {
            DEFAULT_BOT_ROLE.to_string()
        } else {
            role_raw.to_string()
        };
        let preset_base = self
            .selected_preset
            .and_then(|idx| BOT_QUICK_PRESETS.get(idx))
            .map(|p| p.slug_base)
            .or_else(|| {
                self.selected_template_id
                    .as_deref()
                    .filter(|id| !id.starts_with("link:"))
            });
        let slug = if let Some(base) = preset_base.filter(|b| !slugify_ascii(b).is_empty()) {
            next_available_slug(base, &self.existing_bots)
        } else {
            let ascii_name = slugify_ascii(&display_name);
            if ascii_name.len() >= 2 {
                next_available_slug(&ascii_name, &self.existing_bots)
            } else {
                next_available_slug(
                    &generate_bot_slug(&display_name, None, current_epoch_millis()),
                    &self.existing_bots,
                )
            }
        };
        let instructions = self.instructions_composer.text().to_string();
        let tier = if self.lock_safe_tier {
            ApprovalTier::AskEveryTime
        } else {
            self.approval_tier
        };
        let write_mode = if self.lock_safe_tier {
            BotWriteModeChoice::ReadOnly
        } else {
            self.write_mode
        };
        let capabilities = if self.browser_enabled {
            let mut caps = vec![BotCapabilityInput {
                capability: "browser.read".to_string(),
                scope_json: r#"{"enabled":true}"#.to_string(),
            }];
            if self.browser_interact {
                caps.push(BotCapabilityInput {
                    capability: "browser.interact".to_string(),
                    scope_json: "{}".to_string(),
                });
            }
            Some(caps)
        } else {
            None
        };
        if self.subagent_mode == SubagentModeChoice::Manual && self.subagent_slots.is_empty() {
            return Err("직접 지정 모드에서는 서브 에이전트를 1개 이상 추가해 주세요.".to_string());
        }
        if !self.hosts_loaded && (self.hosts_request_seq > 0 || self.hosts_error.is_some()) {
            return Err(
                "실행 기기 목록을 아직 불러오지 못했습니다. 잠시 후 다시 시도하세요.".to_string(),
            );
        }
        if !self
            .hosts
            .iter()
            .any(|h| h.host_id == self.selected_host_id && h.available)
        {
            return Err("선택한 실행 기기에서는 지금 봇을 실행할 수 없습니다.".to_string());
        }
        let subagent_config = Some(self.build_subagent_config());
        let instructions_md = (!instructions.trim().is_empty()).then_some(instructions);
        Ok(CreateBotRequest {
            slug,
            display_name,
            kind: "specialist".to_string(),
            role,
            autonomy_level: tier.autonomy_level(),
            write_mode: Some(write_mode.wire_value().to_string()),
            instructions_md,
            execution_mode: Some(self.execution_mode.as_str().to_string()),
            origin_template_id: self.selected_template_id.clone(),
            exec_host_id: Some(self.selected_host_id.clone()),
            agent_harness: (!self.selected_agent_harness.trim().is_empty())
                .then(|| self.selected_agent_harness.clone()),
            account_id: self.selected_account_id.clone(),
            capabilities,
            avatar_seed: Some(self.effective_avatar_seed()),
            subagent_config,
        })
    }

    fn deep_drill_slug_available(&self) -> bool {
        !self
            .existing_bots
            .iter()
            .any(|bot| bot.slug == DEEP_DRILL_SLUG)
    }
}

fn normalize_subagent_harness(registry: &ProviderRegistry, raw: &str) -> String {
    registry.normalize_or_raw(raw).to_ascii_lowercase()
}

fn provider_kind_matches_harness(
    registry: &ProviderRegistry,
    provider_kind: &str,
    harness: &str,
) -> bool {
    normalize_subagent_harness(registry, provider_kind)
        == normalize_subagent_harness(registry, harness)
}

fn is_archived_picker_bot(bot: &PickerBotEntry) -> bool {
    bot.state.trim().eq_ignore_ascii_case("archived")
}

pub fn next_available_display_name(base: &str, existing: &[PickerBotEntry]) -> String {
    let trimmed = base.trim();
    let is_taken = |candidate: &str| {
        let needle = candidate.trim().to_lowercase();
        existing
            .iter()
            .filter(|bot| !is_archived_picker_bot(bot))
            .any(|bot| bot.name.trim().to_lowercase() == needle)
    };
    if !is_taken(trimmed) {
        return trimmed.to_string();
    }
    for n in 2u32.. {
        let candidate = format!("{trimmed} {n}");
        if !is_taken(&candidate) {
            return candidate;
        }
    }
    trimmed.to_string()
}

pub fn next_available_slug(base_slug: &str, existing: &[PickerBotEntry]) -> String {
    next_available_slug_from_strs(base_slug, existing.iter().map(|bot| bot.slug.as_str()))
}

pub fn next_available_slug_from_strs<'a>(
    base_slug: &str,
    existing_slugs: impl IntoIterator<Item = &'a str>,
) -> String {
    let taken: Vec<String> = existing_slugs
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let clean = slugify_ascii(base_slug);
    let trimmed_base: String = clean
        .chars()
        .take(31)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string();
    let base = if trimmed_base.len() < 2 {
        "bot".to_string()
    } else {
        trimmed_base
    };
    let is_taken = |candidate: &str| {
        let lower = candidate.to_ascii_lowercase();
        taken.iter().any(|s| s == &lower)
    };
    if !is_taken(&base) {
        return base;
    }
    for n in 2u32.. {
        let suffix = format!("-{n}");
        let max_prefix = 31usize.saturating_sub(suffix.len());
        let prefix: String = base
            .chars()
            .take(max_prefix)
            .collect::<String>()
            .trim_end_matches('-')
            .to_string();
        let prefix = if prefix.is_empty() {
            "bot".to_string()
        } else {
            prefix
        };
        let candidate = format!("{prefix}{suffix}");
        if !is_taken(&candidate) {
            return candidate;
        }
    }
    base
}

fn normalize_match_key(input: &str) -> String {
    input
        .trim()
        .to_lowercase()
        .replace([' ', '_', '-', '·'], "")
}

pub fn bot_display_name_matches(existing_name: &str, target_name: &str) -> bool {
    let a = existing_name.trim();
    let b = target_name.trim();
    if a.is_empty() || b.is_empty() {
        return false;
    }
    a.eq_ignore_ascii_case(b) || normalize_match_key(a) == normalize_match_key(b)
}

pub fn match_existing_bot_id<'a>(
    candidates: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
    target_display_name: &str,
) -> Option<String> {
    let target_trimmed = target_display_name.trim();
    if target_trimmed.is_empty() {
        return None;
    }
    let mut normalized_match: Option<String> = None;
    for (bot_id, display_name, state) in candidates {
        if state.trim().eq_ignore_ascii_case("archived") {
            continue;
        }
        let trimmed = display_name.trim();
        if trimmed.eq_ignore_ascii_case(target_trimmed) {
            return Some(bot_id.to_string());
        }
        if normalized_match.is_none() && bot_display_name_matches(trimmed, target_trimmed) {
            normalized_match = Some(bot_id.to_string());
        }
    }
    normalized_match
}

fn harness_display_label(registry: &ProviderRegistry, agent_harness: &str) -> String {
    registry.display_name(agent_harness)
}

fn current_epoch_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn generate_bot_slug(display_name: &str, preset_base: Option<&str>, nonce: u128) -> String {
    let raw_base = preset_base
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| slugify_ascii(display_name));
    let clean_base = slugify_ascii(&raw_base);
    let prefix = if clean_base.is_empty() {
        "bot".to_string()
    } else {
        clean_base
    };
    let suffix = format!("{:04x}", (nonce & 0xFFFF) as u16);
    let max_prefix = 30usize.saturating_sub(suffix.len() + 1);
    let truncated: String = prefix
        .chars()
        .take(max_prefix)
        .collect::<String>()
        .trim_end_matches('-')
        .to_string();
    let final_prefix = if truncated.is_empty() {
        "bot".to_string()
    } else {
        truncated
    };
    format!("{final_prefix}-{suffix}")
}

fn slugify_ascii(input: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_string()
}

pub type SubmitBotHandler = Arc<dyn Fn(CreateBotRequest) + Send + Sync>;
pub type CreateRoomHandler = Arc<dyn Fn(CreateRoomRequest) + Send + Sync>;
pub type CreateRoomPresetHandler = Arc<dyn Fn(PresetRoomProvisionPlan) + Send + Sync>;
pub type CloseAddBotHandler = Arc<dyn Fn() + Send + Sync>;
pub type OpenBotHandler = Arc<dyn Fn(String) + Send + Sync>;

pub struct AddBotModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddBotModalState,
    cursor_blink: CursorBlink,
    pub(crate) list_scroll: ScrollHandle,
    pub(crate) detail_scroll: ScrollHandle,
    pub(crate) form_scroll: ScrollHandle,
    pub(crate) import_scroll: ScrollHandle,
    field_bounds: [Option<Bounds<Pixels>>; 14],
    field_caret_x: [Option<Pixels>; 14],
    instructions_layout: Option<Rc<InstructionsLayout>>,
    instructions_scroll: Option<Pixels>,
    bundle_layout: Option<Rc<InstructionsLayout>>,
    bundle_scroll: Option<Pixels>,
    on_save_instructions: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    on_save_subagent_config: Option<Arc<dyn Fn(String, BotSubagentConfig) + Send + Sync>>,
    on_save_bot_patch: Option<Arc<dyn Fn(String, BotPatchRequest) + Send + Sync>>,
    on_refresh_models: Option<Arc<dyn Fn(String) + Send + Sync>>,
    on_submit: SubmitBotHandler,
    on_create_room: Option<CreateRoomHandler>,
    on_create_room_preset: Option<CreateRoomPresetHandler>,
    on_close: CloseAddBotHandler,
    on_open_bot: Option<OpenBotHandler>,
    import_handlers: AddBotImportHandlers,
}

impl AddBotModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitBotHandler,
        on_close: CloseAddBotHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AddBotModalState::default(),
            cursor_blink: CursorBlink::default(),
            list_scroll: ScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            form_scroll: ScrollHandle::new(),
            import_scroll: ScrollHandle::new(),
            field_bounds: [None; 14],
            field_caret_x: [None; 14],
            instructions_layout: None,
            instructions_scroll: None,
            bundle_layout: None,
            bundle_scroll: None,
            on_save_instructions: None,
            on_save_subagent_config: None,
            on_save_bot_patch: None,
            on_refresh_models: None,
            on_submit,
            on_create_room: None,
            on_create_room_preset: None,
            on_close,
            on_open_bot: None,
            import_handlers: AddBotImportHandlers::default(),
        }
    }

    pub fn set_on_save_instructions(&mut self, handler: Arc<dyn Fn(String, String) + Send + Sync>) {
        self.on_save_instructions = Some(handler);
    }

    pub fn set_on_save_subagent_config(
        &mut self,
        handler: Arc<dyn Fn(String, BotSubagentConfig) + Send + Sync>,
    ) {
        self.on_save_subagent_config = Some(handler);
    }

    pub fn set_on_refresh_models(&mut self, handler: Arc<dyn Fn(String) + Send + Sync>) {
        self.on_refresh_models = Some(handler);
    }

    #[allow(dead_code)]
    pub fn set_on_save_bot_patch(
        &mut self,
        handler: Arc<dyn Fn(String, BotPatchRequest) + Send + Sync>,
    ) {
        self.on_save_bot_patch = Some(handler);
    }

    #[allow(dead_code)]
    pub fn providers(&self) -> &[PickerProvider] {
        &self.state.providers
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry, cx: &mut Context<Self>) {
        self.state.set_registry(registry);
        cx.notify();
    }

    pub fn set_providers(&mut self, providers: Vec<PickerProvider>, cx: &mut Context<Self>) {
        if self.state.set_providers(providers) {
            cx.notify();
        }
    }

    fn trigger_subagent_model_refresh_no_cx(&mut self, provider_id: &str, force: bool) -> bool {
        let Some(canonical) = self.state.begin_subagent_model_refresh(provider_id, force) else {
            return false;
        };
        if let Some(refresh) = &self.on_refresh_models {
            refresh(canonical);
        }
        true
    }

    fn trigger_subagent_model_refresh(
        &mut self,
        provider_id: &str,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if self.trigger_subagent_model_refresh_no_cx(provider_id, force) {
            cx.notify();
        }
    }

    fn maybe_auto_refresh_subagent_provider(&mut self, harness: &str, cx: &mut Context<Self>) {
        if let Some(pid) = self.state.pending_model_refresh_provider_id(harness) {
            self.trigger_subagent_model_refresh(&pid, false, cx);
        }
    }

    fn is_subagent_provider_refreshing(&self, harness: &str) -> bool {
        self.state.is_subagent_provider_refreshing(harness)
    }

    #[allow(dead_code)]
    pub fn open_subagent_editor(&mut self, bot_id: String, config: Option<&BotSubagentConfig>) {
        self.state.reset();
        self.state.mode = AddBotModalMode::EditSubagents;
        self.state.editing_bot_id = Some(bot_id);
        self.state.hydrate_subagent_config(config);
        self.state.active_field = if self.state.subagent_slots.is_empty() {
            AddBotField::Name
        } else {
            AddBotField::SubagentRole0
        };
        let harnesses: Vec<String> = self
            .state
            .subagent_slots
            .iter()
            .map(|s| s.harness.clone())
            .collect();
        for harness in harnesses {
            if let Some(pid) = self.state.pending_model_refresh_provider_id(&harness) {
                self.trigger_subagent_model_refresh_no_cx(&pid, false);
            }
        }
    }

    fn save_subagents(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if self.state.subagent_mode == SubagentModeChoice::Manual
            && self.state.subagent_slots.is_empty()
        {
            self.state.error_message =
                Some("직접 지정 모드에서는 서브 에이전트를 1개 이상 추가해 주세요.".to_string());
            cx.notify();
            return;
        }
        let Some(bot_id) = self.state.editing_bot_id.clone() else {
            return;
        };
        let config = self.state.build_subagent_config();
        self.state.submitting = true;
        self.state.error_message = None;
        if let Some(save) = &self.on_save_subagent_config {
            save(bot_id, config);
        } else if let Some(patch_save) = &self.on_save_bot_patch {
            patch_save(
                bot_id,
                BotPatchRequest {
                    subagent_config: Some(config),
                    ..Default::default()
                },
            );
        }
        cx.notify();
    }

    pub fn open_instructions_editor(&mut self, bot_id: String, instructions: &str) {
        self.state.reset();
        self.state.mode = AddBotModalMode::EditInstructions;
        self.state.active_field = AddBotField::Instructions;
        let existing_identity = self
            .state
            .existing_bots
            .iter()
            .find(|bot| bot.bot_id == bot_id)
            .map(|bot| {
                (
                    bot.slug.clone(),
                    bot.origin_template_id.clone(),
                    bot.name.clone(),
                )
            });
        self.state.editing_bot_id = Some(bot_id);
        if let Some((slug, origin_template_id, name)) = existing_identity {
            self.state
                .set_editing_bot_identity(Some(slug), origin_template_id, Some(&name));
        }
        self.state
            .instructions_composer
            .replace_text_in_range(None, instructions);
        self.state.instructions_composer.set_cursor_utf8(0);
        self.instructions_scroll = None;
        self.instructions_layout = None;
    }

    fn apply_latest_template_instructions(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if self.state.apply_latest_template_instructions() {
            self.instructions_scroll = None;
            self.instructions_layout = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn save_instructions(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting || self.state.instructions_composer.is_composing() {
            return;
        }
        let (Some(bot_id), Some(save)) = (&self.state.editing_bot_id, &self.on_save_instructions)
        else {
            return;
        };
        self.state.submitting = true;
        self.state.error_message = None;
        save(
            bot_id.clone(),
            self.state.instructions_composer.text().to_string(),
        );
        cx.notify();
    }

    fn handle_multiline_shortcut(&mut self, key: &str, cx: &mut Context<Self>) {
        let is_bundle = self.state.active_field == AddBotField::ImportBundleText;
        match key {
            "a" => self.state.active_composer_mut().select_all(),
            "c" | "x" => {
                if let Some(text) = self.state.active_composer().selected_text() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    if key == "x" {
                        self.state
                            .active_composer_mut()
                            .replace_text_in_range(None, "");
                        self.handle_composer_changed();
                    }
                }
            }
            "enter" if self.state.mode == AddBotModalMode::EditInstructions && !is_bundle => {
                self.save_instructions(cx);
            }
            "enter" if is_bundle => {
                self.trigger_import_preview(None, cx);
                return;
            }
            _ => return,
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.stop_propagation();
        cx.notify();
    }

    pub fn set_on_create_room(&mut self, handler: CreateRoomHandler) {
        self.on_create_room = Some(handler);
    }

    pub fn set_on_create_room_preset(&mut self, handler: CreateRoomPresetHandler) {
        self.on_create_room_preset = Some(handler);
    }

    pub fn set_on_open_bot(&mut self, handler: OpenBotHandler) {
        self.on_open_bot = Some(handler);
    }

    pub fn set_import_handlers(&mut self, handlers: AddBotImportHandlers) {
        self.import_handlers = handlers;
    }

    pub fn sync_picker_bots(&mut self, bots: Vec<PickerBotEntry>, cx: &mut Context<Self>) {
        self.state.set_existing_bots(bots);
        cx.notify();
    }

    fn open_avatar_image_picker(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("캐릭터 이미지 선택".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let imported = cx
                .background_executor()
                .spawn(async move { import_custom_avatar_file(&path) })
                .await;
            let _ = this.update(cx, |modal, cx| {
                match imported {
                    Ok((seed, image)) => {
                        modal.state.custom_avatar_seed = Some(seed);
                        modal.state.custom_avatar_preview = Some(image);
                        modal.state.error_message = None;
                    }
                    Err(err) => {
                        modal.state.error_message = Some(err);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn open_existing_bot(&mut self, bot_id: String, cx: &mut Context<Self>) {
        if let Some(handler) = &self.on_open_bot {
            handler(bot_id);
        } else {
            (self.on_close)();
        }
        cx.notify();
    }

    pub(crate) fn update_field_bounds(
        &mut self,
        field: AddBotField,
        bounds: Bounds<Pixels>,
        caret_x: Pixels,
    ) {
        let idx = field.index();
        self.field_bounds[idx] = Some(bounds);
        self.field_caret_x[idx] = Some(caret_x);
    }

    pub(crate) fn trigger_load_templates(&mut self, cx: &mut Context<Self>) {
        self.state.import_state.loading_templates = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_load_templates {
            cb();
        }
        self.trigger_load_role_packs(cx);
    }

    pub(crate) fn trigger_load_role_packs(&mut self, cx: &mut Context<Self>) {
        self.state.import_state.loading_role_packs = true;
        self.state.import_state.role_packs_error = None;
        if let Some(cb) = &self.import_handlers.on_load_role_packs {
            cb();
        }
        cx.notify();
    }

    pub(crate) fn trigger_template_preview(
        &mut self,
        template_id: String,
        pack_version: u32,
        cx: &mut Context<Self>,
    ) {
        self.state.import_state.selected_template_id = Some(template_id.clone());
        self.state.import_state.preview_loading = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_preview_template {
            cb(template_id, pack_version);
        }
        cx.notify();
    }

    pub(crate) fn trigger_import_preview(
        &mut self,
        selected_agent_slug: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.state.active_composer_mut().unmark_text();
        let slug =
            selected_agent_slug.or_else(|| self.state.import_state.selected_agent_slug.clone());
        self.state.import_state.selected_agent_slug = slug.clone();
        self.state.import_state.preview_loading = true;
        self.state.import_state.error_message = None;
        match self.state.import_state.import_mode {
            ImportInputMode::Link => {
                let url = self
                    .state
                    .import_state
                    .url_composer
                    .text()
                    .trim()
                    .to_string();
                if url.is_empty() {
                    self.state.import_state.preview_loading = false;
                    self.state.import_state.active_preview = None;
                    self.state.import_state.error_message =
                        Some("가져올 링크 URL을 입력해 주세요.".to_string());
                    cx.notify();
                    return;
                }
                let sha = self
                    .state
                    .import_state
                    .sha256_composer
                    .text()
                    .trim()
                    .to_string();
                let expected = if sha.is_empty() { None } else { Some(sha) };
                if let Some(cb) = &self.import_handlers.on_preview_link {
                    cb(url, expected, slug);
                }
            }
            ImportInputMode::PasteBundle => {
                let raw = self.state.import_state.bundle_composer.text().to_string();
                if raw.trim().is_empty() {
                    self.state.import_state.preview_loading = false;
                    self.state.import_state.active_preview = None;
                    self.state.import_state.error_message =
                        Some("YAML 또는 BOT.md 본문을 붙여넣어 주세요.".to_string());
                    cx.notify();
                    return;
                }
                if let Some(cb) = &self.import_handlers.on_preview_bundle {
                    cb(raw, None, slug);
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn trigger_import_commit(&mut self, cx: &mut Context<Self>) {
        if !self.state.import_state.can_approve() {
            return;
        }
        let Some(outcome) = &self.state.import_state.active_preview else {
            return;
        };
        let preview = outcome.install_preview.clone();
        let files = outcome.files.clone();
        let policy_epoch = outcome.policy_epoch;
        if self.state.import_state.has_matching_pending_approval()
            && let Some(pending) = self.state.import_state.pending_approval.clone()
            && let Some(cb) = &self.import_handlers.on_approve_commit
        {
            self.state.import_state.committing = true;
            self.state.import_state.error_message = None;
            cb(preview, files, pending.approval_id, policy_epoch);
            cx.notify();
            return;
        }
        if let Some(cb) = &self.import_handlers.on_create_approval {
            self.state.import_state.creating_approval = true;
            self.state.import_state.pending_approval = None;
            self.state.import_state.error_message = None;
            cb(preview, policy_epoch);
            cx.notify();
            return;
        }
        self.state.import_state.committing = true;
        self.state.import_state.error_message = None;
        if let Some(cb) = &self.import_handlers.on_commit_import {
            cb(preview, files, policy_epoch);
        }
        cx.notify();
    }

    pub(crate) fn switch_tab(
        &mut self,
        tab: AddBotTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target_mode = match tab {
            AddBotTab::Create => AddBotModalMode::CreateForm,
            AddBotTab::Gallery | AddBotTab::Import => AddBotModalMode::ImportPack,
        };
        if self.state.mode == target_mode && self.state.active_tab == tab {
            return;
        }
        self.state.active_composer_mut().unmark_text();
        self.state.active_tab = tab;
        self.state.mode = target_mode;
        self.state.error_message = None;
        self.state.import_state.error_message = None;
        self.state.active_field = match tab {
            AddBotTab::Gallery => AddBotField::TemplateSearch,
            AddBotTab::Import => match self.state.import_state.import_mode {
                ImportInputMode::Link => AddBotField::ImportUrl,
                ImportInputMode::PasteBundle => AddBotField::ImportBundleText,
            },
            AddBotTab::Create => AddBotField::Name,
        };
        if tab == AddBotTab::Gallery
            && self.state.import_state.templates.is_empty()
            && !self.state.import_state.loading_templates
        {
            self.trigger_load_templates(cx);
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub(crate) fn render_input_box(
        &self,
        field: AddBotField,
        placeholder: &'static str,
        palette: &'static ThemePalette,
        is_focused: bool,
        caret_visible: bool,
        _cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let composer = match field {
            AddBotField::Search => &self.state.search_composer,
            AddBotField::Name => &self.state.name_composer,
            AddBotField::Role => &self.state.role_composer,
            AddBotField::Instructions => &self.state.instructions_composer,
            AddBotField::LinkUrl => &self.state.link_url_composer,
            AddBotField::TemplateSearch => &self.state.import_state.search_composer,
            AddBotField::ImportUrl => &self.state.import_state.url_composer,
            AddBotField::ImportSha256 => &self.state.import_state.sha256_composer,
            AddBotField::ImportBundleText => &self.state.import_state.bundle_composer,
            AddBotField::RoomName => &self.state.room_name_composer,
            AddBotField::RoomStarter => &self.state.room_starter_composer,
            AddBotField::SubagentRole0 => self
                .state
                .subagent_slots
                .first()
                .map(|s| &s.role_composer)
                .unwrap_or(&self.state.role_composer),
            AddBotField::SubagentRole1 => self
                .state
                .subagent_slots
                .get(1)
                .map(|s| &s.role_composer)
                .unwrap_or(&self.state.role_composer),
            AddBotField::SubagentRole2 => self
                .state
                .subagent_slots
                .get(2)
                .map(|s| &s.role_composer)
                .unwrap_or(&self.state.role_composer),
        };
        let is_active = self.state.active_field == field;
        div()
            .id(gpui::SharedString::from(format!("add-bot-field-{field:?}")))
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(radius::LG))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(if is_active && is_focused {
                palette.active_border()
            } else {
                rgba(palette.line2)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                _cx.listener(move |this, _, window, cx| {
                    this.switch_field(field, window, cx);
                }),
            )
            .child(BotFieldInputHook {
                modal: _cx.entity().clone(),
                field,
                palette,
                placeholder,
                text: composer.text().to_string(),
                selected: composer.selected_range(),
                marked: composer.marked_range(),
                is_active,
                modal_focused: caret_visible,
                pad_x: 12.0,
                pad_y: 9.0,
            })
    }
    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if let Some(bot_id) = self.state.editing_bot_id.clone() {
            match self.state.build_patch_request() {
                Ok(patch) => {
                    self.state.submitting = true;
                    self.state.error_message = None;
                    if let Some(handler) = &self.on_save_bot_patch {
                        handler(bot_id, patch);
                    } else if let Some(handler) = &self.on_save_subagent_config
                        && let Some(cfg) = patch.subagent_config
                    {
                        handler(bot_id, cfg);
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.state.error_message = Some(err);
                    cx.notify();
                }
            }
            return;
        }
        if !self.state.hosts_loaded {
            self.state.error_message = Some(
                "실행 기기 목록을 아직 불러오지 못했습니다. 잠시 후 다시 시도하세요.".to_string(),
            );
            cx.notify();
            return;
        }
        match self.state.build_request() {
            Ok(req) => {
                self.state.submitting = true;
                self.state.error_message = None;
                (self.on_submit)(req);
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn submit_room(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if self.state.active_team_preset().is_some() {
            match self.state.build_room_provision_plan() {
                Ok(plan) => {
                    self.state.submitting = true;
                    self.state.error_message = None;
                    if let Some(handler) = &self.on_create_room_preset {
                        handler(plan);
                    }
                    cx.notify();
                }
                Err(err) => {
                    self.state.error_message = Some(err);
                    cx.notify();
                }
            }
            return;
        }
        match self.state.build_room_request() {
            Ok(req) => {
                self.state.submitting = true;
                self.state.error_message = None;
                if let Some(handler) = &self.on_create_room {
                    handler(req);
                }
                cx.notify();
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    pub(crate) fn switch_field(
        &mut self,
        target: AddBotField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.active_field != target {
            self.state.active_composer_mut().unmark_text();
            self.state.active_field = target;
        }
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn handle_composer_changed(&mut self) {
        self.state.error_message = None;
        if self.state.active_field == AddBotField::Instructions {
            self.instructions_scroll = None;
        }
        if self.state.active_field == AddBotField::ImportBundleText {
            self.bundle_scroll = None;
        }
        if matches!(
            self.state.active_field,
            AddBotField::ImportUrl | AddBotField::ImportSha256 | AddBotField::ImportBundleText
        ) {
            self.state.import_state.active_preview = None;
            self.state.import_state.error_message = None;
        }
        if self.state.active_field == AddBotField::Name {
            self.state.selected_preset = None;
        }
        if self.state.active_field == AddBotField::Search {
            self.state.ensure_valid_picker_selection();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let instructions_active = self.state.active_field == AddBotField::Instructions;
        let bundle_active = self.state.active_field == AddBotField::ImportBundleText;
        let multiline_active = instructions_active || bundle_active;
        if (instructions_active && self.state.submitting)
            || (bundle_active && self.state.import_state.preview_loading)
        {
            return;
        }
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            if multiline_active && !self.state.active_composer().is_composing() {
                self.handle_multiline_shortcut(&ks.key, cx);
            }
            return;
        }
        if multiline_active && matches!(ks.key.as_str(), "up" | "down") {
            let layout_opt = if instructions_active {
                self.instructions_layout.as_ref()
            } else {
                self.bundle_layout.as_ref()
            };
            if !self.state.active_composer().is_composing()
                && let Some(layout) = layout_opt
            {
                let offset = if ks.key == "up" { -1.0 } else { 1.0 };
                let target =
                    gpui::point(layout.caret.x, layout.caret.y + layout.line_height * offset);
                let index = layout.index_at(target);
                self.state.active_composer_mut().set_cursor_utf8(index);
                if instructions_active {
                    self.instructions_scroll = None;
                } else {
                    self.bundle_scroll = None;
                }
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().unmark_text();
                if self.state.link_import_open {
                    self.state.link_import_open = false;
                    self.state.active_field = AddBotField::Search;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if matches!(
                    self.state.mode,
                    AddBotModalMode::ImportPack | AddBotModalMode::CreateRoom
                ) {
                    self.state.mode = AddBotModalMode::Picker;
                    self.state.active_field = AddBotField::Search;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                match self.state.mode {
                    AddBotModalMode::CreateForm => {
                        let mut fields = vec![
                            AddBotField::Name,
                            AddBotField::Role,
                            AddBotField::Instructions,
                        ];
                        if self.state.subagent_mode != SubagentModeChoice::Off {
                            for idx in 0..self.state.subagent_slots.len() {
                                if let Some(field) = AddBotField::subagent_role(idx) {
                                    fields.push(field);
                                }
                            }
                        }
                        let current = fields
                            .iter()
                            .position(|field| *field == self.state.active_field)
                            .unwrap_or(0);
                        let step = if ks.modifiers.shift {
                            fields.len() - 1
                        } else {
                            1
                        };
                        let next = fields[(current + step) % fields.len()];
                        self.switch_field(next, window, cx);
                        if next == AddBotField::Instructions
                            && let Some(layout) = &self.instructions_layout
                        {
                            let viewport = self.form_scroll.bounds();
                            let bottom = layout.viewport.bottom() + px(space::S2U);
                            let top = layout.viewport.top() - px(space::S2U);
                            let mut offset = self.form_scroll.offset();
                            if bottom > viewport.bottom() {
                                offset.y -= bottom - viewport.bottom();
                            } else if top < viewport.top() {
                                offset.y += viewport.top() - top;
                            }
                            self.form_scroll.set_offset(offset);
                        }
                        cx.stop_propagation();
                    }
                    AddBotModalMode::EditSubagents => {
                        let fields: Vec<AddBotField> = (0..self.state.subagent_slots.len())
                            .filter_map(AddBotField::subagent_role)
                            .collect();
                        if !fields.is_empty() {
                            let current = fields
                                .iter()
                                .position(|field| *field == self.state.active_field)
                                .unwrap_or(0);
                            let step = if ks.modifiers.shift {
                                fields.len() - 1
                            } else {
                                1
                            };
                            self.switch_field(fields[(current + step) % fields.len()], window, cx);
                            cx.stop_propagation();
                        }
                    }
                    AddBotModalMode::CreateRoom => {
                        let next = match self.state.active_field {
                            AddBotField::RoomName => AddBotField::RoomStarter,
                            _ => AddBotField::RoomName,
                        };
                        self.switch_field(next, window, cx);
                        cx.stop_propagation();
                    }
                    AddBotModalMode::ImportPack => {
                        let next = match self.state.active_tab {
                            AddBotTab::Create => match self.state.active_field {
                                AddBotField::Name => AddBotField::Role,
                                _ => AddBotField::Name,
                            },
                            AddBotTab::Import => match self.state.import_state.import_mode {
                                ImportInputMode::Link => match self.state.active_field {
                                    AddBotField::ImportUrl => AddBotField::ImportSha256,
                                    _ => AddBotField::ImportUrl,
                                },
                                ImportInputMode::PasteBundle => AddBotField::ImportBundleText,
                            },
                            AddBotTab::Gallery => AddBotField::TemplateSearch,
                        };
                        self.switch_field(next, window, cx);
                        cx.stop_propagation();
                    }
                    AddBotModalMode::Picker | AddBotModalMode::EditInstructions => {}
                }
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                match self.state.mode {
                    _ if multiline_active => {
                        self.state.active_composer_mut().insert_newline();
                        self.handle_composer_changed();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    }
                    AddBotModalMode::EditInstructions => {}
                    AddBotModalMode::EditSubagents => {
                        self.save_subagents(cx);
                    }
                    AddBotModalMode::CreateForm => {
                        self.submit(cx);
                    }
                    AddBotModalMode::CreateRoom => {
                        self.submit_room(cx);
                    }
                    AddBotModalMode::ImportPack => match self.state.active_tab {
                        AddBotTab::Create => self.submit(cx),
                        AddBotTab::Import => self.trigger_import_preview(None, cx),
                        AddBotTab::Gallery => {}
                    },
                    AddBotModalMode::Picker => {
                        if self.state.link_import_open
                            && self.state.active_field == AddBotField::LinkUrl
                        {
                            if let Err(err) = self.state.apply_link_url() {
                                self.state.error_message = Some(err);
                            } else {
                                self.trigger_import_preview(None, cx);
                            }
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        if self.state.active_field != AddBotField::Search {
                            match self.state.picker_selection.clone() {
                                PickerSelection::MyBot(bot_id) => {
                                    self.open_existing_bot(bot_id, cx);
                                }
                                PickerSelection::Template(tpl_id) => {
                                    if let Some(tpl) = BOT_TEMPLATES.iter().find(|t| t.id == tpl_id)
                                    {
                                        self.select_template(tpl, window, cx);
                                    }
                                }
                            }
                        }
                    }
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    self.handle_composer_changed();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().delete() {
                    self.handle_composer_changed();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_left();
                if instructions_active {
                    self.instructions_scroll = None;
                } else if bundle_active {
                    self.bundle_scroll = None;
                }
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_right();
                if instructions_active {
                    self.instructions_scroll = None;
                } else if bundle_active {
                    self.bundle_scroll = None;
                }
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_home();
                if instructions_active {
                    self.instructions_scroll = None;
                } else if bundle_active {
                    self.bundle_scroll = None;
                }
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                self.state.active_composer_mut().move_end();
                if instructions_active {
                    self.instructions_scroll = None;
                } else if bundle_active {
                    self.bundle_scroll = None;
                }
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AddBotPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let text = if matches!(
                self.state.active_field,
                AddBotField::Instructions | AddBotField::ImportBundleText
            ) {
                if self.state.submitting
                    || (self.state.active_field == AddBotField::ImportBundleText
                        && self.state.import_state.preview_loading)
                {
                    return;
                }
                text.replace("\r\n", "\n").replace('\r', "\n")
            } else {
                text.replace(['\r', '\n'], " ")
            };
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &text);
            self.handle_composer_changed();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus_handle.focus(window);
        cx.stop_propagation();
    }
}

impl Focusable for AddBotModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AddBotModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.active_composer().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_composer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.handle_composer_changed();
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
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.handle_composer_changed();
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
        if self.state.active_field == AddBotField::Instructions {
            let layout = self.instructions_layout.as_ref()?;
            return Some(Bounds::new(
                layout.caret,
                size(px(space::S3U), layout.line_height),
            ));
        }
        if self.state.active_field == AddBotField::ImportBundleText {
            let layout = self.bundle_layout.as_ref()?;
            return Some(Bounds::new(
                layout.caret,
                size(px(space::S3U), layout.line_height),
            ));
        }
        let idx = self.state.active_field.index();
        let (bounds, caret_x) = (self.field_bounds[idx], self.field_caret_x[idx]);
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(space::S3U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::legacy::PX9)),
            size(px(space::S3U), px(space::S5U)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let (layout, composer) = match self.state.active_field {
            AddBotField::Instructions => (
                self.instructions_layout.as_ref()?,
                &self.state.instructions_composer,
            ),
            AddBotField::ImportBundleText => (
                self.bundle_layout.as_ref()?,
                &self.state.import_state.bundle_composer,
            ),
            _ => return None,
        };
        let index = layout.index_at(point);
        Some(composer.range_to_utf16(&(index..index)).start)
    }
}

pub(crate) struct BotFieldInputHook {
    pub modal: Entity<AddBotModal>,
    pub field: AddBotField,
    pub palette: &'static ThemePalette,
    pub placeholder: &'static str,
    pub text: String,
    pub selected: Range<usize>,
    pub marked: Option<Range<usize>>,
    pub is_active: bool,
    pub modal_focused: bool,
    pub pad_x: f32,
    pub pad_y: f32,
}

impl IntoElement for BotFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for BotFieldInputHook {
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
        style.size.height = px(space::both_sides(self.pad_y) + type_scale::LH_UI).into();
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
        let clamped = clamp_single_line_canvas_text(
            &self.text,
            self.selected.clone(),
            self.marked.clone(),
            MAX_SINGLE_LINE_CANVAS_BYTES,
        );
        let is_empty = clamped.text.is_empty();
        let display_text: SharedString = if is_empty {
            self.placeholder.into()
        } else {
            clamped.text.as_ref().to_string().into()
        };
        let color = if is_empty {
            rgb(self.palette.fg4)
        } else {
            rgb(self.palette.fg)
        };
        let mut style = window.text_style();
        style.color = color.into();
        style.font_size = px(type_scale::UI).into();
        let len = display_text.len();
        let mut runs = Vec::new();
        if !is_empty && let Some(marked) = &clamped.marked {
            let m_start = marked.start.min(len);
            let m_end = marked.end.min(len);
            if m_start > 0 {
                runs.push(style.to_run(m_start));
            }
            if m_end > m_start {
                let mut m_style = style.clone();
                m_style.underline = Some(UnderlineStyle {
                    thickness: px(border::legacy::W1_5),
                    color: Some(rgb(self.palette.ember).into()),
                    wavy: false,
                });
                runs.push(m_style.to_run(m_end - m_start));
            }
            if m_end < len {
                runs.push(style.to_run(len - m_end));
            }
        }
        if runs.is_empty() {
            runs.push(TextRun {
                len,
                font: style.font(),
                color: color.into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            });
        }
        let line = window
            .text_system()
            .shape_line(display_text, px(type_scale::UI), &runs, None);
        let cursor_utf8 = if is_empty { 0 } else { clamped.selected.end };
        let caret_x = bounds.left() + px(self.pad_x) + line.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| {
            m.update_field_bounds(field, bounds, caret_x);
        });
        Some(line)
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
        if self.is_active {
            let focus = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let clamped = clamp_single_line_canvas_text(
                &self.text,
                self.selected.clone(),
                self.marked.clone(),
                MAX_SINGLE_LINE_CANVAS_BYTES,
            );
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(self.pad_x),
                    bounds.top() + px(self.pad_y),
                );
                let line_height = px(type_scale::LH_UI);
                let _ = line.paint(origin, line_height, window, cx);
                if self.is_active && self.modal_focused {
                    let cursor_utf8 = if clamped.text.is_empty() {
                        0
                    } else {
                        clamped.selected.end
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(border::THICK), line_height),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

struct InstructionsLayout {
    lines: Vec<gpui::WrappedLine>,
    viewport: Bounds<Pixels>,
    origin: Point<Pixels>,
    caret: Point<Pixels>,
    line_height: Pixels,
    scroll: Pixels,
    max_scroll: Pixels,
    text_len: usize,
}

impl InstructionsLayout {
    fn index_at(&self, point: Point<Pixels>) -> usize {
        let mut y = self.origin.y;
        let mut offset = 0;
        for line in &self.lines {
            let height = line.size(self.line_height).height;
            if point.y < y + height {
                let relative = gpui::point(point.x - self.origin.x, (point.y - y).max(px(0.0)));
                let index = line
                    .closest_index_for_position(relative, self.line_height)
                    .unwrap_or_else(|index| index);
                return (offset + index).min(self.text_len);
            }
            y += height;
            offset += line.len() + 1;
        }
        self.text_len
    }
}

impl AddBotModal {
    fn multiline_composer_parts(
        &self,
        field: AddBotField,
    ) -> (
        &ComposerBuffer,
        Option<&Rc<InstructionsLayout>>,
        Option<Pixels>,
    ) {
        match field {
            AddBotField::ImportBundleText => (
                &self.state.import_state.bundle_composer,
                self.bundle_layout.as_ref(),
                self.bundle_scroll,
            ),
            _ => (
                &self.state.instructions_composer,
                self.instructions_layout.as_ref(),
                self.instructions_scroll,
            ),
        }
    }

    fn layout_multiline_composer(
        &self,
        field: AddBotField,
        placeholder: &str,
        bounds: Bounds<Pixels>,
        palette: &'static ThemePalette,
        window: &mut Window,
    ) -> InstructionsLayout {
        let (composer, cached_layout, manual_scroll) = self.multiline_composer_parts(field);
        let clamped = clamp_multiline_canvas_text(
            composer.text(),
            composer.selected_range(),
            composer.marked_range(),
            MAX_MULTILINE_CANVAS_BYTES,
        );
        let text = clamped.text.as_ref();
        let display: SharedString = if text.is_empty() {
            placeholder.to_string().into()
        } else {
            text.to_string().into()
        };
        let pad_x = px(space::S3U);
        let pad_y = px(space::S2U);
        let line_height = px(type_scale::LH_UI);
        let viewport = Bounds::new(
            gpui::point(bounds.left() + pad_x, bounds.top() + pad_y),
            size(
                (bounds.size.width - pad_x - pad_x).max(px(border::HAIRLINE)),
                bounds.size.height - pad_y - pad_y,
            ),
        );
        let runs = build_composer_text_runs(
            display.len(),
            text.is_empty(),
            clamped.marked.as_ref(),
            palette,
            false,
        );
        let lines: Vec<gpui::WrappedLine> = window
            .text_system()
            .shape_text(
                display,
                px(type_scale::UI),
                &runs,
                Some(viewport.size.width),
                None,
            )
            .map(|lines| lines.into_iter().collect())
            .unwrap_or_default();
        let content_height = lines.iter().fold(gpui::Pixels::ZERO, |height, line| {
            height + line.size(line_height).height
        });
        let max_scroll = (content_height - viewport.size.height).max(gpui::Pixels::ZERO);
        let caret = compute_wrapped_caret(
            text,
            clamped.selected.end,
            &lines,
            viewport.origin,
            line_height,
        );
        let scroll = manual_scroll.map_or_else(
            || {
                clamp_composer_scroll(
                    caret.y,
                    content_height,
                    viewport.top(),
                    viewport.bottom(),
                    line_height,
                    cached_layout.map_or(gpui::Pixels::ZERO, |layout| layout.scroll),
                )
            },
            |scroll| scroll.clamp(gpui::Pixels::ZERO, max_scroll),
        );
        InstructionsLayout {
            lines,
            viewport,
            origin: gpui::point(viewport.origin.x, viewport.origin.y - scroll),
            caret: gpui::point(caret.x, caret.y - scroll),
            line_height,
            scroll,
            max_scroll,
            text_len: text.len(),
        }
    }

    fn render_multiline_input(
        &self,
        id: &'static str,
        field: AddBotField,
        placeholder: &'static str,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let active = self.state.active_field == field;
        let editable = active && !self.state.submitting;
        let modal = cx.entity();
        let paint_modal = modal.clone();
        let is_bundle = field == AddBotField::ImportBundleText;
        let editor = gpui::canvas(
            move |bounds, window, cx| {
                let layout = Rc::new(modal.read(cx).layout_multiline_composer(
                    field,
                    placeholder,
                    bounds,
                    palette,
                    window,
                ));
                modal.update(cx, |this, _| {
                    if is_bundle {
                        this.bundle_layout = Some(layout.clone());
                    } else {
                        this.instructions_layout = Some(layout.clone());
                    }
                });
                layout
            },
            move |bounds, layout, window, cx| {
                let focus = paint_modal.read(cx).focus_handle.clone();
                if editable {
                    window.handle_input(
                        &focus,
                        ElementInputHandler::new(bounds, paint_modal.clone()),
                        cx,
                    );
                }
                let composer = {
                    let modal_ref = paint_modal.read(cx);
                    if is_bundle {
                        modal_ref.state.import_state.bundle_composer.clone()
                    } else {
                        modal_ref.state.instructions_composer.clone()
                    }
                };
                let clamped = clamp_multiline_canvas_text(
                    composer.text(),
                    composer.selected_range(),
                    composer.marked_range(),
                    MAX_MULTILINE_CANVAS_BYTES,
                );
                window.with_content_mask(
                    Some(gpui::ContentMask {
                        bounds: layout.viewport,
                    }),
                    |window| {
                        if active && focus.is_focused(window) {
                            paint_wrapped_selection(
                                clamped.text.as_ref(),
                                &clamped.selected,
                                &layout.lines,
                                layout.origin.x,
                                layout.origin.y,
                                layout.viewport.size.width,
                                layout.line_height,
                                selection_highlight_color(palette.mode),
                                window,
                            );
                        }
                        let mut origin = layout.origin;
                        for line in &layout.lines {
                            let _ = line.paint_background(
                                origin,
                                layout.line_height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            let _ = line.paint(
                                origin,
                                layout.line_height,
                                gpui::TextAlign::Left,
                                None,
                                window,
                                cx,
                            );
                            origin.y += line.size(layout.line_height).height;
                        }
                        if editable && caret_visible {
                            window.paint_quad(gpui::fill(
                                Bounds::new(
                                    layout.caret,
                                    size(px(border::THICK), layout.line_height),
                                ),
                                rgb(palette.term_cursor),
                            ));
                        }
                    },
                );
            },
        )
        .w_full()
        .h(px(space::S8U) + px(space::S8U) + px(space::S6U) + px(space::S1U));

        div()
            .id(id)
            .w_full()
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(if active {
                palette.active_border()
            } else {
                rgba(palette.line2)
            })
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    if this.state.submitting {
                        return;
                    }
                    this.switch_field(field, window, cx);
                    if is_bundle {
                        if let Some(layout) = &this.bundle_layout {
                            this.state
                                .import_state
                                .bundle_composer
                                .set_cursor_utf8(layout.index_at(event.position));
                        }
                        this.bundle_scroll = None;
                    } else {
                        if let Some(layout) = &this.instructions_layout {
                            this.state
                                .instructions_composer
                                .set_cursor_utf8(layout.index_at(event.position));
                        }
                        this.instructions_scroll = None;
                    }
                }),
            )
            .on_scroll_wheel(
                cx.listener(move |this, event: &gpui::ScrollWheelEvent, _, cx| {
                    let current_layout = if is_bundle {
                        &this.bundle_layout
                    } else {
                        &this.instructions_layout
                    };
                    if let Some(layout) = current_layout {
                        let next_scroll = (layout.scroll
                            - event.delta.pixel_delta(layout.line_height).y)
                            .clamp(gpui::Pixels::ZERO, layout.max_scroll);
                        if next_scroll != layout.scroll {
                            if is_bundle {
                                this.bundle_scroll = Some(next_scroll);
                            } else {
                                this.instructions_scroll = Some(next_scroll);
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }
                }),
            )
            .child(editor)
    }

    fn render_instructions_input(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.render_multiline_input(
            "bot-instructions-input",
            AddBotField::Instructions,
            "작업 방식이나 프롬프트를 입력하세요",
            caret_visible,
            palette,
            cx,
        )
    }

    pub(crate) fn render_bundle_input(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        self.render_multiline_input(
            "import-bundle-input",
            AddBotField::ImportBundleText,
            "BOT.md, agents.yaml 또는 JSON 구성을 붙여 넣으세요",
            caret_visible,
            palette,
            cx,
        )
    }

    fn render_quick_preset(
        &self,
        idx: usize,
        preset: &BotQuickPreset,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let selected = self.state.selected_preset == Some(idx);
        div()
            .id(("bot-quick-preset", idx))
            .flex_shrink_0()
            .rounded(px(radius::PILL))
            .px(px(space::S2U))
            .py(px(space::S1U))
            .bg(rgb(if selected { palette.s3 } else { palette.s2 }))
            .hover(|style| style.bg(rgb(palette.s3)))
            .border_1()
            .border_color(if selected {
                palette.active_border()
            } else {
                rgba(palette.line)
            })
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.fg))
            .whitespace_nowrap()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.apply_quick_preset(idx, window, cx);
            }))
            .child(preset.display_name)
    }

    fn apply_quick_preset(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        self.state.apply_preset(idx);
        self.form_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.instructions_layout = None;
        self.instructions_scroll = None;
        self.switch_field(AddBotField::Name, window, cx);
    }

    fn select_template(
        &mut self,
        tpl: &BotTemplateItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.state.submitting {
            return;
        }
        self.state.apply_template(tpl);
        self.form_scroll.set_offset(gpui::point(px(0.0), px(0.0)));
        self.instructions_layout = None;
        self.instructions_scroll = None;
        self.switch_field(AddBotField::Name, window, cx);
    }

    fn render_edit_instructions(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let submitting = self.state.submitting;
        let has_latest_template_prompt =
            self.state.pending_latest_template_instructions().is_some();
        let (action_bg, action_fg) = primary_action_style(palette, !submitting);
        let on_close = self.on_close.clone();
        div()
            .id("edit-bot-instructions")
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .max_w(px(dim::legacy::D560))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_wrap_row_between_fit()
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("상세 지침 · 프롬프트"),
                    )
                    .when(has_latest_template_prompt, |row| {
                        row.child(
                            div()
                                .id("load-latest-template-instructions")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::MD))
                                .bg(palette.tint_bg(palette.ember))
                                .hover(|style| style.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(palette.tint_border(palette.ember))
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.ember))
                                .whitespace_nowrap()
                                .when(!submitting, |button| {
                                    button.cursor_pointer().on_click(cx.listener(
                                        |this, _, _, cx| {
                                            this.apply_latest_template_instructions(cx);
                                        },
                                    ))
                                })
                                .child("최신 기본 지침 불러오기"),
                        )
                    }),
            )
            .child(self.render_instructions_input(caret_visible, palette, cx))
            .when_some(self.state.error_message.clone(), |dialog, error| {
                dialog.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.failed))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("cancel-bot-instructions")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|style| style.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .when(!submitting, |button| {
                                button.cursor_pointer().on_click(move |_, _, _| on_close())
                            })
                            .child("취소"),
                    )
                    .child(
                        div()
                            .id("save-bot-instructions")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(action_fg)
                            .whitespace_nowrap()
                            .when(!submitting, |button| button.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| this.save_instructions(cx)))
                            .child(if submitting {
                                "저장 중…"
                            } else {
                                "저장"
                            }),
                    ),
            )
    }

    fn render_picker_view(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        _viewport_height: Pixels,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on_close_header = self.on_close.clone();
        let search_active = self.state.active_field == AddBotField::Search;
        let link_active = self.state.active_field == AddBotField::LinkUrl;
        let filtered_bots = self.state.filtered_existing_bots();
        let filtered_templates = self.state.filtered_templates();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let header = div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .px(px(space::S5U))
            .py(px(space::S3_5U))
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(render_body_title_bold(palette).child("봇 고르기"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(self.render_quick_preset(0, &BOT_QUICK_PRESETS[0], palette, cx))
                    .child(self.render_quick_preset(
                        UI_DESIGN_PRESET_INDEX,
                        &BOT_QUICK_PRESETS[UI_DESIGN_PRESET_INDEX],
                        palette,
                        cx,
                    ))
                    .child(self.render_quick_preset(
                        MARKET_RESEARCH_PRESET_INDEX,
                        &BOT_QUICK_PRESETS[MARKET_RESEARCH_PRESET_INDEX],
                        palette,
                        cx,
                    ))
                    .child(
                        div()
                            .id("add-bot-curated-packs-btn")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(AddBotTab::Gallery, window, cx);
                            }))
                            .child("큐레이션 팩"),
                    )
                    .child(
                        div()
                            .id("add-bot-from-link-btn")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(AddBotTab::Import, window, cx);
                            }))
                            .child(icon_svg(
                                IconName::ExternalLink,
                                12.0,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                            .child("링크에서"),
                    )
                    .child(
                        div()
                            .id("add-bot-create-room-btn")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.open_create_room();
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(icon_svg(IconName::Bots, 12.0, Hsla::from(rgb(palette.fg3))))
                            .child("그룹 대화 만들기"),
                    )
                    .child(
                        div()
                            .id("add-bot-blank-btn")
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.state.open_blank_form();
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(icon_svg(IconName::Plus, 12.0, Hsla::from(rgb(palette.fg2))))
                            .child("빈 봇"),
                    )
                    .child(
                        div()
                            .id("add-bot-close")
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_header())
                            .child("✕"),
                    ),
            );

        let mut category_chips = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U))
            .px(px(space::S3U))
            .pt(px(space::S2_5U))
            .pb(px(space::S2U));
        for (idx, cat) in PickerCategory::ALL.iter().copied().enumerate() {
            let active = self.state.selected_category == cat;
            category_chips = category_chips.child(
                div()
                    .id(("picker-cat-chip", idx))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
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
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.selected_category = cat;
                        this.state.ensure_valid_picker_selection();
                        cx.notify();
                    }))
                    .child(cat.label()),
            );
        }

        let mut left_items = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .px(px(space::S3U))
            .py(px(space::S2U));

        if matches!(
            self.state.selected_category,
            PickerCategory::All | PickerCategory::MyBots
        ) {
            let my_header = if self.state.existing_bots.is_empty() {
                "내 봇".to_string()
            } else {
                format!("내 봇 {}", filtered_bots.len())
            };
            left_items = left_items.child(
                div()
                    .pt(px(space::S1_5U))
                    .pb(px(space::S1U))
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg4))
                    .child(my_header),
            );
            if filtered_bots.is_empty() {
                left_items = left_items.child(
                    div()
                        .mx(px(space::S1U))
                        .p(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg3))
                        .child("아직 봇이 없습니다. 아래에서 고르거나 위의 빈 봇으로 시작하세요."),
                );
            } else {
                for (ix, bot) in filtered_bots.iter().enumerate() {
                    let bot_id = bot.bot_id.clone();
                    let selected = matches!(
                        &self.state.picker_selection,
                        PickerSelection::MyBot(id) if id == &bot_id
                    );
                    let tone = bot.status_tone();
                    let pip_hex = palette.tone_hex(tone);
                    let status_line = bot.status_summary();
                    let ground_hex = if selected { palette.s2 } else { palette.s1 };
                    left_items = left_items.child(
                        div()
                            .id(("picker-my-bot", ix))
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .px(px(space::S2_5U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(if selected {
                                rgb(palette.s2)
                            } else {
                                crate::theme::transparent()
                            })
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .border_1()
                            .border_color(if selected {
                                palette.active_border()
                            } else {
                                crate::theme::transparent()
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.picker_selection =
                                    PickerSelection::MyBot(bot_id.clone());
                                cx.notify();
                            }))
                            .child({
                                let fallback_key = format!("{}{}", bot.bot_id, bot.role);
                                let resolved = resolve_bot_avatar(
                                    bot.avatar_seed.as_deref(),
                                    &fallback_key,
                                    palette.agents.len(),
                                );
                                render_resolved_bot_avatar(
                                    &resolved,
                                    palette,
                                    Some(pip_hex),
                                    26.0,
                                    ground_hex,
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .text_size(px(type_scale::legacy::T12))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(bot.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(type_scale::legacy::T10_5))
                                            .text_color(rgb(palette.fg4))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(status_line),
                                    ),
                            )
                            .child(div().size(px(space::S1_5U)).rounded_full().bg(rgb(pip_hex))),
                    );
                }
            }
        }

        for group in PickerCategory::TEMPLATE_GROUPS {
            let group_items: Vec<&BotTemplateItem> = filtered_templates
                .iter()
                .copied()
                .filter(|t| t.category == group)
                .collect();
            if group_items.is_empty() {
                continue;
            }
            left_items = left_items.child(
                div()
                    .pt(px(space::S2_5U))
                    .pb(px(space::S1U))
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg4))
                    .child(group.label()),
            );
            if self.state.selected_category == group
                && let Some(hint) = group.role_hint()
            {
                left_items = left_items.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .mb(px(space::S1U))
                        .p(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg2))
                                .child(hint.primary),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg3))
                                .child(hint.secondary),
                        )
                        .child(
                            div()
                                .id("picker-coding-curated-cta")
                                .mt(px(space::S0_5U))
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S1_5U))
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.switch_tab(AddBotTab::Gallery, window, cx);
                                }))
                                .child(div().flex_1().min_w_0().child(hint.curated_cta))
                                .child(icon_svg(
                                    IconName::ChevronRight,
                                    12.0,
                                    Hsla::from(rgb(palette.fg3)),
                                )),
                        ),
                );
            }
            for (tpl_idx, tpl) in group_items.into_iter().enumerate() {
                let tpl_id = tpl.id;
                let selected = matches!(
                    &self.state.picker_selection,
                    PickerSelection::Template(id) if *id == tpl_id
                );
                let has_existing = self.state.matching_existing_bot(tpl).is_some();
                let mut row = div()
                    .id(("picker-tpl-row", (group as usize) * 64 + tpl_idx))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::MD))
                    .bg(if selected {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        crate::theme::transparent()
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.picker_selection = PickerSelection::Template(tpl_id);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .child(icon_svg(
                                IconName::Bots,
                                14.0,
                                Hsla::from(rgb(if selected { palette.fg } else { palette.fg3 })),
                            ))
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(if selected {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if selected {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg2)
                                    })
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(tpl.title),
                            ),
                    );
                if has_existing {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::PILL))
                            .bg(palette.tint_bg(palette.ember))
                            .border_1()
                            .border_color(palette.tint_border(palette.ember))
                            .text_size(px(type_scale::XS3))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.ember))
                            .whitespace_nowrap()
                            .child("이미 있음"),
                    );
                } else if tpl.needs_setup {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S1_5U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child("연결 필요"),
                    );
                }
                left_items = left_items.child(row);
            }
        }

        if filtered_bots.is_empty() && filtered_templates.is_empty() {
            left_items = left_items.child(
                div()
                    .mx(px(space::S1U))
                    .mt(px(space::S2U))
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("찾는 봇이나 템플릿이 없습니다. 위의 빈 봇으로 직접 만들어 보세요."),
            );
        }

        let left_scroll = crate::ui_components::render_block_scroll_viewport(
            "picker-left-scroll",
            &self.list_scroll,
            left_items,
        );
        let left_col = div()
            .w(px(dim::legacy::D292))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .pt(px(space::S3U))
                    .child(
                        div()
                            .id("add-bot-search-input")
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .flex()
                            .items_center()
                            .gap(px(space::S1_5U))
                            .px(px(space::S2_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if search_active {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_field(AddBotField::Search, window, cx);
                            }))
                            .child(icon_svg(
                                IconName::Search,
                                13.0,
                                Hsla::from(rgb(palette.fg4)),
                            ))
                            .child(div().flex_1().min_w_0().child(BotFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddBotField::Search,
                                palette,
                                placeholder: "내 봇과 템플릿 찾기",
                                text: self.state.search_composer.text().to_string(),
                                selected: self.state.search_composer.selected_range(),
                                marked: self.state.search_composer.marked_range(),
                                is_active: search_active,
                                modal_focused: caret_visible,
                                pad_x: 2.0,
                                pad_y: 7.0,
                            })),
                    ),
            )
            .child(category_chips)
            .child(left_scroll);

        let right_detail = self.render_picker_detail_pane(palette, cx);

        let mut root = div()
            .id("add-bot-modal")
            .relative()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D800))
            .h(px(dim::legacy::D680))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .flex()
            .flex_col()
            .child(header);

        if self.state.link_import_open {
            let (link_bg, link_fg) = primary_action_style(
                palette,
                !self.state.link_url_composer.text().trim().is_empty(),
            );
            root = root.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S5U))
                    .py(px(space::S3U))
                    .bg(rgb(palette.sunk))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("링크에서 봇 패키지 가져오기"),
                            )
                            .child(
                                div()
                                    .min_w(px(dim::legacy::D140))
                                    .max_w_full()
                                    .flex_1()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg4))
                                    .child(
                                        "HTTPS 주소를 확인한 뒤 안전한 물어보는 상태로 불러옵니다",
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("add-bot-link-input")
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.bg))
                                    .border_1()
                                    .border_color(if link_active {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line2)
                                    })
                                    .cursor_text()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.switch_field(AddBotField::LinkUrl, window, cx);
                                    }))
                                    .child(BotFieldInputHook {
                                        modal: cx.entity().clone(),
                                        field: AddBotField::LinkUrl,
                                        palette,
                                        placeholder: "https://example.com/bot-pack.json",
                                        text: self.state.link_url_composer.text().to_string(),
                                        selected: self.state.link_url_composer.selected_range(),
                                        marked: self.state.link_url_composer.marked_range(),
                                        is_active: link_active,
                                        modal_focused: caret_visible,
                                        pad_x: 10.0,
                                        pad_y: 8.0,
                                    }),
                            )
                            .child(
                                div()
                                    .id("add-bot-link-apply")
                                    .flex_shrink_0()
                                    .px(px(space::S3U))
                                    .py(px(space::S2U))
                                    .rounded(px(radius::legacy::R8))
                                    .bg(link_bg)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(link_fg)
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Err(err) = this.state.apply_link_url() {
                                            this.state.error_message = Some(err);
                                        } else {
                                            this.focus_handle.focus(window);
                                            this.trigger_import_preview(None, cx);
                                        }
                                        cx.notify();
                                    }))
                                    .child("가져오기"),
                            ),
                    )
                    .when_some(self.state.error_message.as_ref(), |d, err| {
                        d.child(
                            div()
                                .px(px(space::S2_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R6))
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(danger_fg)
                                .child(err.clone()),
                        )
                    }),
            );
        }

        root.child(
            div()
                .flex_1()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .min_h_0()
                .overflow_hidden()
                .child(left_col)
                .child(right_detail),
        )
    }

    fn render_picker_detail_pane(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut detail = div()
            .w_full()
            .min_w_0()
            .px(px(space::S5U))
            .py(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U));

        match &self.state.picker_selection {
            PickerSelection::MyBot(bot_id) => {
                if let Some(bot) = self
                    .state
                    .existing_bots
                    .iter()
                    .find(|b| &b.bot_id == bot_id)
                {
                    let bot_id_open = bot.bot_id.clone();
                    let bot_clone = bot.clone();
                    let tone = bot.status_tone();
                    let pip_hex = palette.tone_hex(tone);
                    let (open_bg, open_fg) = primary_action_style(palette, true);
                    let tier_label = ApprovalTier::from_level(bot.autonomy_level).label();
                    let fallback_key = format!("{}{}", bot.bot_id, bot.role);
                    let resolved = resolve_bot_avatar(
                        bot.avatar_seed.as_deref(),
                        &fallback_key,
                        palette.agents.len(),
                    );

                    detail = detail
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S3U))
                                .child(render_resolved_bot_avatar(
                                    &resolved,
                                    palette,
                                    Some(pip_hex),
                                    40.0,
                                    palette.s1,
                                ))
                                .child(
                                    render_fill_column_compact()
                                        .child(
                                            div()
                                                .text_size(px(type_scale::BODY))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(bot.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(type_scale::legacy::T12))
                                                .text_color(rgb(palette.fg4))
                                                .child(format!("내 봇 · {}", bot.status_summary())),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .id("picker-open-my-bot")
                                        .flex_shrink_0()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1U))
                                        .px(px(space::S3U))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::legacy::R8))
                                        .bg(open_bg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(open_fg)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_existing_bot(bot_id_open.clone(), cx);
                                        }))
                                        .child(icon_svg(
                                            IconName::ChevronRight,
                                            13.0,
                                            Hsla::from(open_fg),
                                        ))
                                        .child("열기"),
                                )
                                .child(
                                    div()
                                        .id("picker-clone-my-bot")
                                        .flex_shrink_0()
                                        .px(px(space::S3U))
                                        .py(px(space::S1_5U))
                                        .rounded(px(radius::legacy::R8))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.state.clone_from_bot(&bot_clone);
                                            this.focus_handle.focus(window);
                                            cx.notify();
                                        }))
                                        .child("복제해서 새로 만들기"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("지금 하는 일"),
                        );

                    let mut doing_card = div()
                        .p(px(space::S3U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap(px(space::S1_5U));
                    if bot.active_runs.is_empty() {
                        doing_card = doing_card
                            .child(div().text_size(px(type_scale::legacy::T12)).text_color(rgb(palette.fg3)).child(
                            "지금 진행 중인 작업이 없습니다. 열기로 들어가 바로 대화를 시작하세요.",
                        ));
                    } else {
                        for run in bot.active_runs.iter().take(3) {
                            let dot_color = if run.running {
                                palette.running
                            } else {
                                palette.idle
                            };
                            doing_card = doing_card.child(
                                render_row_between_clamped()
                                    .child(
                                        render_fill_row()
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .size(px(space::S1_5U))
                                                    .rounded_full()
                                                    .bg(rgb(dot_color)),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(px(type_scale::legacy::T12))
                                                    .text_color(rgb(palette.fg))
                                                    .child(run.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_size(px(type_scale::legacy::T10_5))
                                            .text_color(rgb(palette.fg4))
                                            .whitespace_nowrap()
                                            .child(run.state_label.clone()),
                                    ),
                            );
                        }
                    }
                    detail = detail.child(doing_card).child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg4))
                            .child("마지막 대화"),
                    );

                    let last_msg_card = div()
                        .p(px(space::S3U))
                        .rounded(px(radius::LG))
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
                                .text_color(rgb(palette.fg3))
                                .child(match &bot.last_message {
                                    Some(msg) => format!("{} · {}", bot.name, msg.timestamp_label),
                                    None => format!("{} · 대화 기록", bot.name),
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .child(match &bot.last_message {
                                    Some(msg) => msg.preview.clone(),
                                    None => "아직 주고받은 대화가 없습니다.".to_string(),
                                }),
                        );

                    let host_display = if bot.exec_host_id.as_deref().unwrap_or("local") == "local"
                    {
                        "이 Mac"
                    } else {
                        bot.exec_host_id.as_deref().unwrap_or("원격 호스트")
                    };

                    detail = detail
                        .child(last_msg_card)
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("켜져 있는 것"),
                        )
                        .child(
                            div()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .flex()
                                .flex_col()
                                .child(render_bundle_row(
                                    "권한",
                                    tier_label,
                                    "켜짐",
                                    palette.done,
                                    palette,
                                    false,
                                ))
                                .child(render_bundle_row(
                                    "실행 위치",
                                    host_display,
                                    "연결됨",
                                    palette.done,
                                    palette,
                                    true,
                                )),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("여기서 바꾸지 않습니다. 고치려면 열기로 들어가야 하고, 이 창은 고르는 자리입니다."),
                        );
                    return crate::ui_components::render_block_scroll_viewport(
                        "picker-detail-scroll",
                        &self.detail_scroll,
                        detail,
                    );
                }
            }
            PickerSelection::Template(tpl_id) => {
                if let Some(tpl) = BOT_TEMPLATES.iter().find(|t| t.id == *tpl_id) {
                    let matching_bot = self.state.matching_existing_bot(tpl).cloned();
                    let (use_bg, use_fg) = primary_action_style(palette, true);
                    let tpl_clone = *tpl;
                    let avatar_idx = BOT_TEMPLATES
                        .iter()
                        .position(|t| t.id == tpl.id)
                        .unwrap_or(0);

                    if let Some(existing) = matching_bot {
                        let existing_id = existing.bot_id.clone();
                        detail = detail.child(
                            div()
                                .p(px(space::S3U))
                                .rounded(px(radius::LG))
                                .bg(palette.tint_bg(palette.needs))
                                .border_1()
                                .border_color(palette.tint_border(palette.needs))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg))
                                        .child(format!(
                                            "이미 {} 봇이 있습니다. 또 만들어도 되지만 같은 대상을 봅니다.",
                                            existing.name
                                        )),
                                )
                                .child(
                                    div()
                                        .id("picker-open-dup-bot")
                                        .flex_shrink_0()
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.open_existing_bot(existing_id.clone(), cx);
                                        }))
                                        .child("있는 봇 열기"),
                                ),
                        );
                    }

                    detail = detail
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(space::S2_5U))
                                .child(render_resolved_bot_avatar(
                                    &ResolvedBotAvatar::Preset(avatar_idx % PRESET_COUNT),
                                    palette,
                                    None,
                                    40.0,
                                    palette.s1,
                                ))
                                .child(
                                    render_fill_column_compact()
                                        .child(
                                            div()
                                                .text_size(px(type_scale::BODY))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(tpl.title),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.fg4))
                                                .child(format!(
                                                    "{} · Nara 제공",
                                                    tpl.category.label()
                                                )),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .child(tpl.summary),
                        )
                        .child(
                            div()
                                .id("picker-use-template-btn")
                                .w_full()
                                .px(px(space::S4U))
                                .py(px(space::legacy::PX9))
                                .rounded(px(radius::legacy::R8))
                                .bg(use_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(use_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.select_template(&tpl_clone, window, cx);
                                }))
                                .child("이 템플릿 쓰기"),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("첫 메시지는 이렇게 옵니다"),
                        )
                        .child(
                            div()
                                .p(px(space::S3U))
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .flex()
                                .flex_col()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("{} · 이 대화에서", tpl.title)),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .child(tpl.sample_message),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg3))
                                        .child(tpl.sample_note),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg4))
                                .child("실제 결과가 아니라 예시입니다. 무엇을 보게 될지 설치 전에 보여 줍니다."),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("함께 설치됩니다"),
                        );

                    let mut comes_card = div()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col();
                    for (idx, item) in tpl.bundle_items.iter().enumerate() {
                        let status_hex = match item.status {
                            BundleItemStatus::Included => palette.done,
                            BundleItemStatus::StartsOff => palette.idle,
                            BundleItemStatus::NotConnected => palette.needs,
                        };
                        comes_card = comes_card.child(render_bundle_row(
                            item.title,
                            item.detail,
                            item.status.label(),
                            status_hex,
                            palette,
                            idx > 0,
                        ));
                    }
                    detail = detail
                        .child(comes_card)
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg3))
                                .child("자동화는 꺼진 채로 들어옵니다. 템플릿을 설치했다고 반복 작업이 조용히 돌기 시작하지 않습니다."),
                        );
                    return crate::ui_components::render_block_scroll_viewport(
                        "picker-detail-scroll",
                        &self.detail_scroll,
                        detail,
                    );
                }
            }
        }

        let detail = detail.child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .text_color(rgb(palette.fg3))
                .child("왼쪽에서 봇이나 템플릿을 선택하세요."),
        );
        crate::ui_components::render_block_scroll_viewport(
            "picker-detail-scroll",
            &self.detail_scroll,
            detail,
        )
    }

    fn render_create_form(
        &self,
        caret_visible: bool,
        viewport_width: f32,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let submitting = self.state.submitting;
        let can_submit = !submitting && !self.state.name_composer.text().trim().is_empty();
        let on_close_header = self.on_close.clone();
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let name_active = self.state.active_field == AddBotField::Name;
        let role_active = self.state.active_field == AddBotField::Role;
        let show_mention_hint = self.state.selected_template_id.as_deref() == Some(DEEP_DRILL_SLUG)
            && self.state.deep_drill_slug_available();
        let selected_tier = if self.state.lock_safe_tier {
            ApprovalTier::AskEveryTime
        } else {
            self.state.approval_tier
        };

        let mut host_list = div().flex().flex_col().gap(px(space::S1U));
        for (idx, host) in self.state.hosts.iter().enumerate() {
            let selected = self.state.selected_host_id == host.host_id;
            let host_id = host.host_id.clone();
            let is_resolving = self.state.resolve_host_id.as_deref() == Some(&host.host_id);
            let mut row = div()
                .id(("add-bot-host-row", idx))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .px(px(space::S3U))
                .py(px(space::S2U))
                .rounded(px(radius::MD))
                .bg(if selected {
                    rgb(palette.s2)
                } else {
                    rgb(palette.sunk)
                })
                .border_1()
                .border_color(if selected {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .when(host.available, |d| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.selected_host_id = host_id.clone();
                            this.state.resolve_host_id = None;
                            cx.notify();
                        }))
                })
                .child(
                    render_fill_row()
                        .child(icon_svg(
                            if host.available {
                                IconName::Check
                            } else {
                                IconName::Alert
                            },
                            13.0,
                            Hsla::from(rgb(if host.available {
                                palette.done
                            } else {
                                palette.fg4
                            })),
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if host.available {
                                            rgb(palette.fg)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(host.label.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T10_5))
                                        .text_color(rgb(palette.fg4))
                                        .child(
                                            host.blocked_reason
                                                .clone()
                                                .unwrap_or_else(|| host.subtitle.clone()),
                                        ),
                                ),
                        ),
                );
            if !host.available {
                let resolve_id = host.host_id.clone();
                row = row.child(
                    div()
                        .id(("resolve-host-btn", idx))
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if is_resolving {
                                this.state.resolve_host_id = None;
                            } else {
                                this.state.resolve_host_id = Some(resolve_id.clone());
                            }
                            cx.notify();
                        }))
                        .child("해결"),
                );
            } else if host.is_default {
                row = row.child(
                    div()
                        .px(px(space::S2U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child("기본"),
                );
            }
            host_list = host_list.child(row);
            if is_resolving && let Some(hint) = &host.resolve_hint {
                host_list = host_list.child(
                    div()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(hint.clone()),
                );
            }
        }

        let descriptors = self.state.registry.descriptors();
        let mut agent_row = render_wrap_row_tight_clamped();
        if descriptors.is_empty() {
            agent_row = agent_row.child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("연결된 프로바이더가 아직 없습니다."),
            );
        } else {
            for (idx, desc) in descriptors.iter().enumerate() {
                let active = self.state.selected_agent_harness == desc.id;
                let harness = desc.id.clone();
                let label = self.state.registry.display_name(&desc.id);
                agent_row = agent_row.child(
                    div()
                        .id(("add-bot-agent", idx))
                        .flex_1()
                        .min_w_0()
                        .py(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(if active {
                            rgb(palette.s2)
                        } else {
                            rgb(palette.sunk)
                        })
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .border_1()
                        .border_color(if active {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_center()
                        .text_size(px(type_scale::legacy::T12))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            rgb(palette.fg)
                        } else {
                            rgb(palette.fg3)
                        })
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.selected_agent_harness = harness.clone();
                            if let Some(aid) = &this.state.selected_account_id
                                && !this.state.accounts.iter().any(|a| {
                                    a.account.enabled
                                        && a.account.archived_at.is_none()
                                        && &a.account.id == aid
                                        && provider_kind_matches_harness(
                                            &this.state.registry,
                                            &a.account.provider_kind,
                                            &harness,
                                        )
                                })
                            {
                                this.state.selected_account_id = None;
                            }
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        }
        let selected_agent_hint = self
            .state
            .registry
            .resolve(&self.state.selected_agent_harness)
            .or_else(|| descriptors.first())
            .map(agent_outcome_hint)
            .unwrap_or_else(|| "기본 워크스페이스 에이전트 런타임으로 실행합니다.".to_string());

        let selected_write_mode = if self.state.lock_safe_tier {
            BotWriteModeChoice::ReadOnly
        } else {
            self.state.write_mode
        };
        let mut tier_row = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line));
        for (idx, mode) in BotWriteModeChoice::ALL.iter().copied().enumerate() {
            let active = selected_write_mode == mode;
            let locked = self.state.lock_safe_tier;
            tier_row = tier_row.child(
                div()
                    .id(("add-bot-write-mode", idx))
                    .w_full()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        rgba(palette.line2)
                    } else {
                        crate::theme::transparent()
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .when(!locked, |row| {
                        row.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.write_mode = mode;
                                cx.notify();
                            }))
                    })
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if active {
                                rgb(palette.fg)
                            } else if locked {
                                rgb(palette.fg4)
                            } else {
                                rgb(palette.fg2)
                            })
                            .child(mode.label()),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(if locked && !active {
                                rgb(palette.fg4)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(mode.description()),
                    ),
            );
        }

        let avatar_preview = if let Some(img_arc) = &self.state.custom_avatar_preview {
            render_custom_avatar_image(img_arc, palette, None, 52.0, palette.s1)
        } else {
            render_resolved_bot_avatar(
                &ResolvedBotAvatar::Preset(self.state.selected_avatar_preset % PRESET_COUNT),
                palette,
                None,
                52.0,
                palette.s1,
            )
        };

        let mut avatar_selector_row = div()
            .grid()
            .grid_cols(if viewport_width >= dim::legacy::D560 {
                8
            } else {
                4
            })
            .w_full()
            .flex_shrink_0()
            .gap(px(space::S1_5U));
        for (idx, name) in PRESET_NAMES.iter().enumerate() {
            let active = self.state.custom_avatar_seed.is_none()
                && (self.state.selected_avatar_preset % PRESET_COUNT) == idx;
            avatar_selector_row = avatar_selector_row.child(
                div()
                    .id(("add-bot-avatar-preset", idx))
                    .tab_index(0)
                    .focusable()
                    .focus(|style| style.shadow(palette.settings_outline(rgb(palette.ring).into())))
                    .tooltip(crate::ui_components::build_room_hint_tooltip(
                        name.as_str(),
                        palette,
                    ))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            this.state.select_avatar_preset(idx);
                            cx.stop_propagation();
                            cx.notify();
                        }
                    }))
                    .py(px(space::S2U))
                    .px(px(space::S0_5U))
                    .min_w_0()
                    .rounded(px(radius::MD))
                    .flex_col()
                    .gap(px(space::legacy::PX5))
                    .bg(if active {
                        rgb(palette.brand_tile_bg)
                    } else {
                        rgb(palette.bg)
                    })
                    .when(!active, |tile| tile.hover(|s| s.bg(rgb(palette.s2))))
                    .border_1()
                    .border_color(if active {
                        rgb(palette.brand_amber)
                    } else {
                        gpui::transparent_black().into()
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.select_avatar_preset(idx);
                        cx.notify();
                    }))
                    .child(render_resolved_bot_avatar(
                        &ResolvedBotAvatar::Preset(idx),
                        palette,
                        None,
                        space::legacy::PX36,
                        palette.s1,
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(modal_layout::AVATAR_CAPTION_LINE_PX))
                            .font_weight(if active {
                                FontWeight::BOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(rgb(if active {
                                palette.brand_amber
                            } else {
                                palette.fg2
                            }))
                            .child(name.as_str()),
                    ),
            );
        }
        let custom_avatar_active = self.state.custom_avatar_seed.is_some();
        let upload_avatar = div()
            .id("add-bot-upload-avatar")
            .w(px(modal_layout::AVATAR_UPLOAD_WIDTH_PX))
            .h(px(space::legacy::PX36))
            .flex_shrink_0()
            .rounded(px(radius::MD))
            .bg(rgb(if custom_avatar_active {
                palette.s2
            } else {
                palette.s1
            }))
            .hover(|s| s.bg(rgb(palette.s2)))
            .border_1()
            .border_color(if custom_avatar_active {
                palette.active_border()
            } else {
                rgba(palette.line)
            })
            .flex()
            .items_center()
            .justify_center()
            .gap(px(space::S1_5U))
            .text_size(px(type_scale::legacy::T13))
            .line_height(px(type_scale::LH_UI))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .cursor_pointer()
            .tab_index(0)
            .focusable()
            .focus(|style| style.shadow(palette.settings_outline(rgb(palette.ring).into())))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    cx.stop_propagation();
                    this.open_avatar_image_picker(cx);
                }
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                this.open_avatar_image_picker(cx);
            }))
            .child(icon_svg(
                IconName::Plus,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.fg)),
            ))
            .child(
                div()
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .child("이미지 추가"),
            );

        let mut quick_presets = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
            quick_presets = quick_presets.child(self.render_quick_preset(idx, preset, palette, cx));
        }

        let identity = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::legacy::PX5))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S3_5U))
                    .child(
                        div()
                            .id("add-bot-avatar-preview")
                            .relative()
                            .flex_shrink_0()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_avatar_image_picker(cx);
                            }))
                            .child(avatar_preview)
                            .child(
                                div()
                                    .absolute()
                                    .right(px(-space::S0_5U))
                                    .bottom(px(-space::S0_5U))
                                    .size(px(space::legacy::PX18))
                                    .rounded_full()
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon_svg(
                                        IconName::Pencil,
                                        10.0,
                                        Hsla::from(rgb(palette.fg2)),
                                    )),
                            ),
                    )
                    .child(
                        render_fill_column_sm()
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("이름"),
                            )
                            .child(
                                div()
                                    .id("add-bot-name-input")
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .rounded(px(radius::MD))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(if name_active {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line2)
                                    })
                                    .cursor_text()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.switch_field(AddBotField::Name, window, cx);
                                    }))
                                    .child(BotFieldInputHook {
                                        modal: cx.entity().clone(),
                                        field: AddBotField::Name,
                                        palette,
                                        placeholder: "예: 리서치 봇",
                                        text: self.state.name_composer.text().to_string(),
                                        selected: self.state.name_composer.selected_range(),
                                        marked: self.state.name_composer.marked_range(),
                                        is_active: name_active,
                                        modal_focused: caret_visible,
                                        pad_x: 12.0,
                                        pad_y: 9.0,
                                    }),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .max_w(px(modal_layout::AVATAR_GRID_WIDTH_PX))
                    .mx_auto()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::legacy::PX3_5))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .line_height(px(space::S3_5U))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("기본 아바타"),
                    )
                    .child(avatar_selector_row)
                    .child(
                        div()
                            .mt(px(space::legacy::PX11))
                            .flex()
                            .child(upload_avatar),
                    ),
            );

        let mut form_body = render_padded_section_column()
            .child(quick_presets)
            .child(identity)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("무엇을 하는 봇인가요"),
                    )
                    .child(
                        div()
                            .id("add-bot-role-input")
                            .w_full()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if role_active {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_field(AddBotField::Role, window, cx);
                            }))
                            .child(BotFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddBotField::Role,
                                palette,
                                placeholder: "누구이고 무엇을 하는지 한두 문장으로",
                                text: self.state.role_composer.text().to_string(),
                                selected: self.state.role_composer.selected_range(),
                                marked: self.state.role_composer.marked_range(),
                                is_active: role_active,
                                modal_focused: caret_visible,
                                pad_x: 12.0,
                                pad_y: 9.0,
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child("봇의 역할을 간단히 설명해 주세요."),
                    ),
            )
            .when(show_mention_hint, |form_body| {
                form_body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg3))
                        .child(DEEP_DRILL_MENTION_HINT),
                )
            })
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("상세 지침 · 프롬프트 (선택)"),
                    )
                    .child(self.render_instructions_input(caret_visible, palette, cx))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child("다른 봇과 협업하려면 지침에 @딥드릴 처럼 봇 이름을 적거나 대화 중 @멘션으로 호출할 수 있습니다."),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("어디서 돌까요"),
                    )
                    .child(host_list)
                    .when_some(self.state.hosts_error.clone(), |d, err| {
                        d.child(
                            render_danger_notice(danger_bg, danger_border, danger_fg)
                                .child(format!("실행 기기 목록을 불러오지 못했습니다: {err}")),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child("봇이 쓰는 파일과 터미널이 이 기기에 생깁니다."),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("어느 에이전트로"),
                    )
                    .child(agent_row)
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg4))
                            .child(selected_agent_hint),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("권한 기준"),
                    )
                    .child(tier_row),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .p(px(space::S2_5U))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("내장 브라우저"),
                            )
                            .child(
                                div()
                                    .px(px(space::S2U))
                                    .py(px(space::S0_5U))
                                    .rounded_full()
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child("로컬 · 클라우드 지원"),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("add-bot-browser-read")
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::SM))
                                    .bg(if self.state.browser_enabled {
                                        rgb(palette.s2)
                                    } else {
                                        crate::theme::transparent()
                                    })
                                    .border_1()
                                    .border_color(if self.state.browser_enabled {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(if self.state.browser_enabled {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if self.state.browser_enabled {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg3)
                                    })
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.browser_enabled = !this.state.browser_enabled;
                                        if !this.state.browser_enabled {
                                            this.state.browser_interact = false;
                                        }
                                        cx.notify();
                                    }))
                                    .child(if self.state.browser_enabled {
                                        "✓ 내장 브라우저 사용"
                                    } else {
                                        "내장 브라우저 사용 안 함"
                                    }),
                            )
                            .child(
                                div()
                                    .id("add-bot-browser-interact")
                                    .flex_1()
                                    .min_w_0()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::SM))
                                    .bg(if self.state.browser_enabled && self.state.browser_interact {
                                        rgb(palette.s2)
                                    } else {
                                        crate::theme::transparent()
                                    })
                                    .border_1()
                                    .border_color(if self.state.browser_enabled && self.state.browser_interact {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line)
                                    })
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(if self.state.browser_enabled && self.state.browser_interact {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .text_color(if !self.state.browser_enabled {
                                        rgb(palette.fg4)
                                    } else if self.state.browser_interact {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg3)
                                    })
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if this.state.browser_enabled {
                                            this.state.browser_interact = !this.state.browser_interact;
                                            cx.notify();
                                        }
                                    }))
                                    .child(if self.state.browser_enabled && self.state.browser_interact {
                                        "✓ 페이지 조작 (매번 확인)"
                                    } else {
                                        "페이지 조작 (매번 확인)"
                                    }),
                            ),
                    ),
            )
            .child(self.render_subagent_section(caret_visible, palette, cx))
            .when(!self.state.accounts.is_empty(), |body| {
                let acct_label = self.state.selected_account_label();
                body.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex_shrink_0()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .max_w_full()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child("기본 실행 계정"),
                        )
                        .child(
                            div()
                                .id("add-bot-cycle-account")
                                .flex_shrink_0()
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::legacy::R6))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.cycle_account();
                                    cx.notify();
                                }))
                                .child(acct_label),
                        ),
                )
            });

        if !self.state.selected_template_badge_chips.is_empty() {
            let mut chips = render_fixed_wrap_row_tight();
            for (label, tone) in &self.state.selected_template_badge_chips {
                let color_hex = palette.tone_hex(*tone);
                chips = chips.child(
                    div()
                        .px(px(space::S2_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(if *tone == StatusTone::Needs {
                            palette.tint_bg(color_hex)
                        } else {
                            rgb(palette.sunk)
                        })
                        .border_1()
                        .border_color(if *tone == StatusTone::Needs {
                            palette.tint_border(color_hex)
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(if *tone == StatusTone::Needs {
                            rgb(color_hex)
                        } else {
                            rgb(palette.fg3)
                        })
                        .child(label.clone()),
                );
            }
            form_body = form_body.child(chips);
        }

        if let Some(err) = &self.state.error_message {
            form_body = form_body.child(
                render_danger_notice(danger_bg, danger_border, danger_fg).child(err.clone()),
            );
        }

        let form_scroll = crate::ui_components::render_block_scroll_viewport(
            "add-bot-create-scroll",
            &self.form_scroll,
            form_body,
        );

        let is_editing = self.state.editing_bot_id.is_some();
        let card = div()
            .id("add-bot-modal")
            .relative()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D680))
            .h(px(dim::legacy::D680))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(if is_editing { "봇 수정" } else { "새 봇" }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(space::S1U))
                                    .px(px(space::S2_5U))
                                    .py(px(space::S0_5U))
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(icon_svg(
                                        IconName::Shield,
                                        11.5,
                                        Hsla::from(rgb(palette.fg3)),
                                    ))
                                    .child(selected_tier.short_label()),
                            )
                            .child(
                                div()
                                    .id("add-bot-close")
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_close_header())
                                    .child("✕"),
                            ),
                    ),
            )
            .child(form_scroll);

        card.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .pt(px(space::S2U))
                .child(
                    div()
                        .id("add-bot-back-to-templates")
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .px(px(space::S2_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R8))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg2))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.mode = AddBotModalMode::Picker;
                            this.switch_field(AddBotField::Search, window, cx);
                        }))
                        .child("템플릿에서"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .min_w(px(dim::legacy::D120))
                                .max_w_full()
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg4))
                                .child("바깥에 남기는 동작마다 물어보는 상태로 만들어집니다"),
                        )
                        .child(
                            div()
                                .id("add-bot-submit")
                                .flex_shrink_0()
                                .px(px(space::S3_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R8))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.submit(cx);
                                }))
                                .child(if submitting {
                                    if is_editing {
                                        "저장 중…"
                                    } else {
                                        "만드는 중…"
                                    }
                                } else if is_editing {
                                    "저장"
                                } else {
                                    "만들기"
                                }),
                        ),
                ),
        )
    }

    fn render_subagent_section(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mode = self.state.subagent_mode;
        let summary_badge = match mode {
            SubagentModeChoice::Off => "끄기".to_string(),
            SubagentModeChoice::Auto => {
                format!("자동 · 최대 {}개", self.state.subagent_max_concurrency)
            }
            SubagentModeChoice::Manual => {
                format!("직접 지정 · {}개", self.state.subagent_slots.len())
            }
        };

        let mut mode_row = render_wrap_row_tight_clamped();
        for (idx, choice) in SubagentModeChoice::ALL.iter().copied().enumerate() {
            let active = mode == choice;
            mode_row = mode_row.child(
                div()
                    .id(("add-bot-subagent-mode", idx))
                    .flex_shrink_0()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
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
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.set_subagent_mode(choice);
                        if let Some(last) =
                            this.state.subagent_slots.last().map(|s| s.harness.clone())
                        {
                            this.maybe_auto_refresh_subagent_provider(&last, cx);
                        }
                        cx.notify();
                    }))
                    .child(choice.label()),
            );
        }

        let mut card = div()
            .flex_shrink_0()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .p(px(space::S2_5U))
            .rounded(px(radius::legacy::R8))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                render_wrap_row_between_clamped()
                    .child(render_label_semibold_muted(palette).child("서브 에이전트"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded_full()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child(summary_badge),
                    ),
            )
            .child(mode_row);

        if mode == SubagentModeChoice::Off {
            return card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg4))
                    .child("서브 에이전트에게 일을 맡기지 않습니다."),
            );
        }

        let mut concurrency_pills = div().flex().items_center().gap(px(space::S1U));
        for count in 1u8..=3 {
            let active = self.state.subagent_max_concurrency == count;
            concurrency_pills = concurrency_pills.child(
                div()
                    .id(("add-bot-subagent-conc", count as usize))
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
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
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.subagent_max_concurrency = count;
                        cx.notify();
                    }))
                    .child(format!("{count}")),
            );
        }

        card = card.child(
            render_wrap_row_between_clamped()
                .child(crate::ui_components::render_limit_switch(
                    "add-bot-subagent-failover",
                    "한도 도달 시 자동 전환",
                    palette,
                ))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .whitespace_nowrap()
                                .child("동시 실행"),
                        )
                        .child(concurrency_pills),
                ),
        );
        card = card.child(crate::ui_components::nara::nara_limit_switch_reason(
            palette,
        ));

        if mode == SubagentModeChoice::Auto && self.state.subagent_slots.is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg4))
                    .child("연결된 구독 계정이 2개 이상이면 작업 특성에 맞게 서브 에이전트를 자동 배정합니다."),
            );
        }

        for (slot_idx, slot) in self.state.subagent_slots.iter().enumerate() {
            card = card.child(self.render_subagent_slot_card(
                slot_idx,
                slot,
                caret_visible,
                palette,
                cx,
            ));
        }

        if self.state.effective_subagent_providers().is_empty() {
            card = card.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 프로바이더가 없습니다. 서버 연결 후 다시 확인해 주세요."),
            );
        }

        if self.state.subagent_slots.len() < MAX_SUBAGENT_SLOTS
            && !self.state.effective_subagent_providers().is_empty()
        {
            card = card.child(
                div()
                    .id("add-bot-subagent-add")
                    .w_full()
                    .py(px(space::S1_5U))
                    .px(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s1))
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_center()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.add_subagent_slot();
                        if let Some(last) =
                            this.state.subagent_slots.last().map(|s| s.harness.clone())
                        {
                            this.maybe_auto_refresh_subagent_provider(&last, cx);
                        }
                        cx.notify();
                    }))
                    .child("+ 서브 에이전트 추가"),
            );
        }

        card
    }

    fn render_subagent_slot_card(
        &self,
        slot_idx: usize,
        slot: &SubagentSlotDraft,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let providers = self.state.effective_subagent_providers();
        let mut provider_pills = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        if providers.is_empty() {
            provider_pills = provider_pills.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 프로바이더가 없습니다."),
            );
        }
        for (p_ix, prov) in providers.iter().enumerate() {
            let active = normalize_subagent_harness(&self.state.registry, &slot.harness)
                == normalize_subagent_harness(&self.state.registry, &prov.id);
            let pid = prov.id.clone();
            provider_pills = provider_pills.child(
                div()
                    .id(("add-bot-subagent-prov", slot_idx * 32 + p_ix))
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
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
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.set_subagent_slot_harness(slot_idx, &pid);
                        this.maybe_auto_refresh_subagent_provider(&pid, cx);
                        cx.notify();
                    }))
                    .child(prov.display_name.clone()),
            );
        }

        let models = self.state.models_for_subagent_provider(&slot.harness);
        let mut model_pills = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        let default_model_active = slot.model.is_none();
        model_pills = model_pills.child(
            div()
                .id(("add-bot-subagent-model-default", slot_idx))
                .flex_shrink_0()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::SM))
                .bg(if default_model_active {
                    rgb(palette.s2)
                } else {
                    crate::theme::transparent()
                })
                .border_1()
                .border_color(if default_model_active {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .text_size(px(type_scale::legacy::T10_5))
                .text_color(if default_model_active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.state.set_subagent_slot_model(slot_idx, None);
                    cx.notify();
                }))
                .child("기본"),
        );
        for (m_ix, m) in models.iter().enumerate() {
            let active = slot.model.as_deref() == Some(m.id.as_str());
            let mid = m.id.clone();
            model_pills = model_pills.child(
                div()
                    .id(("add-bot-subagent-model", slot_idx * 32 + m_ix))
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state
                            .set_subagent_slot_model(slot_idx, Some(mid.clone()));
                        cx.notify();
                    }))
                    .child(m.label.clone()),
            );
        }

        let effort_choices = self
            .state
            .effort_choices_for_subagent_slot(&slot.harness, slot.model.as_deref());
        let mut effort_pills = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        for (e_ix, (wire, label)) in effort_choices.iter().enumerate() {
            let active = slot.effort.as_deref() == wire.as_deref();
            let next_effort = wire.clone();
            effort_pills = effort_pills.child(
                div()
                    .id(("add-bot-subagent-effort", slot_idx * 16 + e_ix))
                    .flex_shrink_0()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T10_5))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state
                            .set_subagent_slot_effort(slot_idx, next_effort.clone());
                        cx.notify();
                    }))
                    .child(label.clone()),
            );
        }
        let show_effort_row = !effort_choices.is_empty();
        let models_refreshing = self.is_subagent_provider_refreshing(&slot.harness);
        let models_notice = self
            .state
            .subagent_models_status_notice(&slot.harness, models_refreshing);
        let refresh_pid = normalize_subagent_harness(&self.state.registry, &slot.harness);

        let matching_accounts = self.state.accounts_for_subagent_provider(&slot.harness);
        let acct_label = self.state.subagent_slot_account_label(slot);

        let role_field = AddBotField::subagent_role(slot_idx);
        let role_preset_row = {
            let mut row = div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_wrap()
                .gap(px(space::S1U));
            for (r_ix, preset) in SUBAGENT_ROLE_PRESETS.iter().enumerate() {
                let text = (*preset).to_string();
                row = row.child(
                    div()
                        .id(("add-bot-subagent-role-preset", slot_idx * 16 + r_ix))
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = this.state.subagent_slots.get_mut(slot_idx) {
                                s.role_composer.clear();
                                s.role_composer.replace_text_in_range(None, &text);
                                cx.notify();
                            }
                        }))
                        .child(*preset),
                );
            }
            row
        };

        let mut card = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                render_row_between_clamped()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("서브 에이전트 #{}", slot_idx + 1)),
                    )
                    .child(
                        div()
                            .id(("add-bot-subagent-remove", slot_idx))
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.remove_subagent_slot(slot_idx);
                                cx.notify();
                            }))
                            .child("삭제"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child("프로바이더"),
                    )
                    .child(provider_pills),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        render_row_between()
                            .child(
                                div()
                                    .whitespace_nowrap()
                                    .text_size(px(type_scale::legacy::T10_5))
                                    .text_color(rgb(palette.fg3))
                                    .child("모델"),
                            )
                            .when(!refresh_pid.is_empty(), |row| {
                                let pid_for_refresh = refresh_pid.clone();
                                row.child(
                                    div()
                                        .id(("add-bot-subagent-refresh-models", slot_idx))
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::S2U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line))
                                        .text_size(px(type_scale::XS3))
                                        .text_color(rgb(palette.fg2))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.trigger_subagent_model_refresh(
                                                &pid_for_refresh,
                                                true,
                                                cx,
                                            );
                                        }))
                                        .child(if models_refreshing {
                                            "불러오는 중..."
                                        } else {
                                            "모델 새로고침"
                                        }),
                                )
                            }),
                    )
                    .child(model_pills)
                    .when_some(models_notice, |section, msg| {
                        section.child(
                            div()
                                .w_full()
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child(msg),
                        )
                    }),
            )
            .when(show_effort_row, |card| {
                card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S1U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg3))
                                .child("추론 강도"),
                        )
                        .child(effort_pills),
                )
            })
            .child(
                render_wrap_row_between_clamped()
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .whitespace_nowrap()
                            .child("구독 계정"),
                    )
                    .child(if matching_accounts.is_empty() {
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child("자동 선택")
                            .into_any_element()
                    } else {
                        div()
                            .id(("add-bot-subagent-account", slot_idx))
                            .flex_shrink_0()
                            .px(px(space::S2U))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.cycle_subagent_slot_account(slot_idx);
                                cx.notify();
                            }))
                            .child(acct_label)
                            .into_any_element()
                    }),
            );

        if let Some(field) = role_field {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child("역할 메모 (선택)"),
                    )
                    .child(self.render_input_box(
                        field,
                        "예: 코드 검증 및 테스트 보완",
                        palette,
                        caret_visible,
                        caret_visible,
                        cx,
                    ))
                    .child(role_preset_row),
            );
        }

        card
    }

    fn render_edit_subagents(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let submitting = self.state.submitting;
        let (action_bg, action_fg) = primary_action_style(palette, !submitting);
        let on_close = self.on_close.clone();
        let scroll = crate::ui_components::render_block_scroll_viewport(
            "edit-bot-subagents-scroll",
            &self.form_scroll,
            self.render_subagent_section(caret_visible, palette, cx),
        );
        div()
            .id("edit-bot-subagents")
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .max_w(px(dim::legacy::D620))
            .h(px(dim::legacy::D620))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("서브 에이전트 설정"),
            )
            .child(scroll)
            .when_some(self.state.error_message.clone(), |dialog, error| {
                dialog.child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.failed))
                        .child(error),
                )
            })
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .justify_end()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("cancel-bot-subagents")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|style| style.bg(rgb(palette.s3)))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .when(!submitting, |button| {
                                button.cursor_pointer().on_click(move |_, _, _| on_close())
                            })
                            .child("취소"),
                    )
                    .child(
                        div()
                            .id("save-bot-subagents")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(action_fg)
                            .whitespace_nowrap()
                            .when(!submitting, |button| button.cursor_pointer())
                            .on_click(cx.listener(|this, _, _, cx| this.save_subagents(cx)))
                            .child(if submitting {
                                "저장 중…"
                            } else {
                                "저장"
                            }),
                    ),
            )
    }

    fn render_import_pack_view(
        &self,
        is_focused: bool,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let active_tab = self.state.active_tab;
        let submitting = self.state.import_state.committing;
        let creating_approval = self.state.import_state.creating_approval;
        let has_pending_approval = self.state.import_state.has_matching_pending_approval();
        let can_approve = self.state.import_state.can_approve();
        let on_close_header = self.on_close.clone();
        let (action_bg, action_fg) = primary_action_style(palette, can_approve);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut tab_bar = div()
            .flex()
            .items_center()
            .gap(px(space::S1U))
            .p(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line));
        for tab in AddBotTab::ALL {
            let is_tab_active = active_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .id(gpui::SharedString::from(format!("add-bot-tab-{tab:?}")))
                    .flex_1()
                    .min_w_0()
                    .px(px(space::S2U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(if is_tab_active {
                        rgb(palette.s2)
                    } else {
                        crate::theme::transparent()
                    })
                    .border_1()
                    .border_color(if is_tab_active {
                        rgba(palette.line2)
                    } else {
                        crate::theme::transparent()
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(if is_tab_active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if is_tab_active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.switch_tab(tab, window, cx);
                    }))
                    .child(tab.label()),
            );
        }

        let mut card = div()
            .id("add-bot-import-modal")
            .relative()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D720))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(render_truncated_body_title(palette).child("봇 가져오기 · 큐레이션 팩"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("import-back-picker")
                                    .flex_shrink_0()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.state.mode = AddBotModalMode::Picker;
                                        this.switch_field(AddBotField::Search, window, cx);
                                    }))
                                    .child("봇 고르기"),
                            )
                            .child(
                                div()
                                    .id("add-bot-import-close")
                                    .flex_shrink_0()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_close_header())
                                    .child("✕"),
                            ),
                    ),
            )
            .child(tab_bar.flex_shrink_0());

        let mut import_scroll_body = render_padded_section_column();

        match active_tab {
            AddBotTab::Gallery => {
                import_scroll_body = import_scroll_body.child(
                    render_gallery_tab(self, palette, is_focused, caret_visible, cx)
                        .flex_shrink_0(),
                );
            }
            AddBotTab::Import => {
                import_scroll_body = import_scroll_body.child(
                    render_import_tab(self, palette, is_focused, caret_visible, cx).flex_shrink_0(),
                );
            }
            AddBotTab::Create => {}
        }

        if let Some(err) = &self.state.import_state.error_message {
            import_scroll_body = import_scroll_body.child(
                render_danger_notice(danger_bg, danger_border, danger_fg).child(err.clone()),
            );
        }

        card = card.child(crate::ui_components::render_block_scroll_viewport(
            "add-bot-import-scroll",
            &self.import_scroll,
            import_scroll_body,
        ));

        let footer_hint = if has_pending_approval
            && let Some(pending) = &self.state.import_state.pending_approval
        {
            format!(
                "승인 대기 ID: {} · 확인 후 '승인 및 설치'를 눌러 주세요",
                pending.approval_id
            )
        } else {
            match active_tab {
                AddBotTab::Import => {
                    "안전 미리보기 후 차단 항목이 없을 때만 승인할 수 있습니다".to_string()
                }
                AddBotTab::Gallery | AddBotTab::Create => {
                    "카드를 선택하면 읽기 전용 안전 요약이 표시됩니다 · Esc 돌아가기".to_string()
                }
            }
        };

        card.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .pt(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg4))
                        .child(footer_hint),
                )
                .when(has_pending_approval && !submitting, |d| {
                    d.child(
                        div()
                            .id("add-bot-import-cancel-approval")
                            .flex_shrink_0()
                            .px(px(space::S2_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::legacy::R8))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.import_state.clear_pending_approval();
                                cx.notify();
                            }))
                            .child("취소"),
                    )
                })
                .child(
                    div()
                        .id("add-bot-import-approve")
                        .flex_shrink_0()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R8))
                        .bg(action_bg)
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(action_fg)
                        .whitespace_nowrap()
                        .when(can_approve, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_import_commit(cx);
                            }))
                        })
                        .child(if submitting {
                            "설치 중…"
                        } else if creating_approval {
                            "승인 요청 중…"
                        } else if has_pending_approval {
                            "승인 및 설치"
                        } else {
                            "승인"
                        }),
                ),
        )
    }

    fn render_preset_bot_preview_row(
        &self,
        prefix_order: Option<usize>,
        bot: &RoomPresetBotTemplate,
        palette: &'static ThemePalette,
    ) -> gpui::Div {
        let already_exists = self.state.has_existing_bot_for_preset(bot.display_name);
        let title = match prefix_order {
            Some(order) => format!("{order}. {}", bot.display_name),
            None => bot.display_name.to_string(),
        };
        let status_badge = if already_exists {
            crate::theme::status_pill(palette, "✓", "이미 있음", StatusTone::Done)
        } else {
            crate::theme::status_pill(palette, "+", "자동 생성", StatusTone::Needs)
        };
        div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .py(px(space::S1U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(dim::legacy::D180))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(title),
                    )
                    .when_some(bot.resolve_harness(&self.state.registry), |row, harness| {
                        row.child(render_bot_model_badge(
                            &harness_display_label(&self.state.registry, &harness),
                            palette,
                        ))
                    })
                    .child(
                        div()
                            .min_w(px(dim::legacy::D120))
                            .flex_1()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(bot.role),
                    ),
            )
            .child(status_badge)
    }

    fn render_create_room_view(
        &self,
        is_focused: bool,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let on_close_header = self.on_close.clone();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let active_team_preset = self.state.active_team_preset();
        let has_members = active_team_preset.is_some() || !self.state.room_member_ids.is_empty();
        let can_submit = !self.state.submitting
            && !self.state.room_name_composer.text().trim().is_empty()
            && has_members;
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let missing_preset_bots = active_team_preset
            .map(|preset| {
                preset
                    .helper_bots
                    .iter()
                    .chain(preset.member_bots.iter())
                    .filter(|bot| !self.state.has_existing_bot_for_preset(bot.display_name))
                    .count()
            })
            .unwrap_or(0);

        let mut presets_row = render_fixed_wrap_row_tight();
        for (ix, preset) in ROOM_PRESET_STARTERS.iter().enumerate() {
            let is_selected = self.state.selected_room_preset == Some(ix);
            presets_row = presets_row.child(
                div()
                    .id(("add-room-preset", ix))
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(if is_selected {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if is_selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(if is_selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if is_selected {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.state.apply_room_preset(ix);
                        this.focus_handle.focus(window);
                        cx.notify();
                    }))
                    .child(preset.title),
            );
        }

        let mut mode_row = div()
            .w_full()
            .min_w_0()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S2U));
        for (ix, (mode, desc)) in [
            (
                RoomMode::Pipeline,
                "봇끼리 턴을 넘깁니다. 전달 횟수가 방의 한도를 넘으면 멈춥니다.",
            ),
            (
                RoomMode::Standup,
                "참여 봇이 순서대로 한 번씩 현황을 공유하고 자동 완료됩니다.",
            ),
            (
                RoomMode::Coordinator,
                "@봇 멘션으로 대상을 지정하거나 첫 번째 봇이 위임을 조율합니다.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.state.room_mode == mode;
            let mode_label = mode.display_label();
            let next_mode = mode.clone();
            mode_row = mode_row.child(
                div()
                    .id(("add-room-mode", ix))
                    .flex_1()
                    .min_w(px(dim::legacy::D140))
                    .p(px(space::S2_5U))
                    .rounded(px(radius::LG))
                    .bg(if active {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.sunk)
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.room_mode = next_mode.clone();
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg2)
                            })
                            .child(mode_label),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(desc),
                    ),
            );
        }

        let mut members_box = render_fixed_wrap_row_tight();
        if let Some(preset) = active_team_preset {
            let total_bots = preset.helper_bots.len() + preset.member_bots.len();
            let existing_count = total_bots.saturating_sub(missing_preset_bots);
            let summary_line = if missing_preset_bots > 0 {
                format!(
                    "한 번에 준비: 이미 있는 봇 {existing_count}개 사용 · 새 봇 {missing_preset_bots}개 자동 생성"
                )
            } else {
                format!(
                    "필요한 봇 {existing_count}개가 모두 준비되어 있어 바로 그룹 대화를 만듭니다."
                )
            };

            let mut team_col = div().w_full().flex().flex_col().gap(px(space::S2U));
            if !preset.helper_bots.is_empty() {
                let mut helper_card = render_sunk_compact_card(palette).child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child("보조 봇 (자동 준비 · 대화 중 @멘션으로 호출)"),
                );
                for bot in preset.helper_bots {
                    helper_card =
                        helper_card.child(self.render_preset_bot_preview_row(None, bot, palette));
                }
                team_col = team_col.child(helper_card);
            }

            let mut members_card = render_sunk_compact_card(palette).child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(summary_line),
            );
            for (ix, bot) in preset.member_bots.iter().enumerate() {
                members_card = members_card.child(self.render_preset_bot_preview_row(
                    Some(ix + 1),
                    bot,
                    palette,
                ));
            }
            team_col = team_col.child(members_card);
            members_box = members_box.child(team_col);
        } else if self.state.existing_bots.is_empty() {
            members_box = members_box.child(
                div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child("등록된 봇이 없습니다. 위의 팀 프리셋 5종 중 하나를 고르면 필요한 봇과 그룹 대화를 한 번에 만들 수 있습니다."),
            );
        } else {
            for (ix, bot) in self
                .state
                .existing_bots
                .iter()
                .filter(|b| AddBotModalState::is_room_eligible_picker_bot(b))
                .enumerate()
            {
                let bot_id = bot.bot_id.clone();
                let order_pos = self
                    .state
                    .room_member_ids
                    .iter()
                    .position(|id| id == &bot_id);
                let selected = order_pos.is_some();
                let label = match order_pos {
                    Some(pos) => format!("{}. {}", pos + 1, bot.name),
                    None => bot.name.clone(),
                };
                let chip_bg_hex = if selected { palette.s3 } else { palette.s2 };
                let avatar = resolve_bot_avatar(
                    bot.avatar_seed.as_deref(),
                    &bot.bot_id,
                    palette.agents.len(),
                );
                let mut chip = div()
                    .id(("add-room-member", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(chip_bg_hex))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.toggle_room_member(&bot_id);
                        cx.notify();
                    }))
                    .child(render_resolved_bot_avatar(
                        &avatar,
                        palette,
                        None,
                        16.0,
                        chip_bg_hex,
                    ))
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if selected {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg3)
                            })
                            .child(label),
                    );
                if let Some(badge) = bot.provider_badge.as_deref() {
                    chip = chip.child(render_bot_model_badge(badge, palette));
                }
                members_box = members_box.child(chip);
            }
            if self.state.room_member_ids.len() == 1 {
                members_box = members_box.child(
                    div()
                        .w_full()
                        .pt(px(space::S0_5U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.needs))
                        .child("멀티 봇 협업은 서로 다른 봇 2개 이상 선택을 권장합니다."),
                );
            }
        }

        let selected_preset_desc = self
            .state
            .selected_room_preset
            .and_then(|ix| ROOM_PRESET_STARTERS.get(ix))
            .map(|preset| preset.description);

        let mut presets_section = div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg2))
                    .child("빠른 프리셋"),
            )
            .child(presets_row);
        if let Some(desc) = selected_preset_desc {
            presets_section = presets_section.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(desc),
            );
        }

        let mut members_header = render_row_between().child(
            render_label_semibold_muted(palette).child(if active_team_preset.is_some() {
                "참여 봇 (순서대로 발언)"
            } else {
                "참여 봇 (누른 순서대로 발언)"
            }),
        );
        if active_team_preset.is_some() && !self.state.existing_bots.is_empty() {
            members_header = members_header.child(
                div()
                    .id("room-switch-manual-members")
                    .flex_shrink_0()
                    .whitespace_nowrap()
                    .px(px(space::S2U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::legacy::R6))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.state.selected_room_preset = None;
                        cx.notify();
                    }))
                    .child("직접 봇 고르기"),
            );
        }

        let mut form_body = div()
            .w_full()
            .py(px(space::S1_5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(presets_section)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("그룹 대화 이름"),
                    )
                    .child(self.render_input_box(
                        AddBotField::RoomName,
                        "예: 신사업·기능 검증 파이프라인",
                        palette,
                        is_focused,
                        caret_visible,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("진행 방식 (제한된 턴)"),
                    )
                    .child(mode_row),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U))
                    .child(members_header)
                    .child(members_box),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("시작 안내 (선택)"),
                    )
                    .child(self.render_input_box(
                        AddBotField::RoomStarter,
                        "첫 턴에 전달할 목적이나 질문을 입력하세요",
                        palette,
                        is_focused,
                        caret_visible,
                        cx,
                    )),
            );

        if let Some(err) = &self.state.error_message {
            form_body = form_body.child(
                render_danger_notice(danger_bg, danger_border, danger_fg).child(err.clone()),
            );
        }

        let submit_label = if self.state.submitting {
            if active_team_preset.is_some() {
                "봇과 그룹 대화를 만드는 중…".to_string()
            } else {
                "만드는 중…".to_string()
            }
        } else if active_team_preset.is_some() && missing_preset_bots > 0 {
            format!("봇 {missing_preset_bots}개 생성 후 그룹 대화 만들기")
        } else {
            "그룹 대화 만들기".to_string()
        };

        let scroll = crate::ui_components::render_block_scroll_viewport(
            "add-room-form-scroll",
            &self.form_scroll,
            form_body,
        );

        div()
            .id("add-room-modal")
            .relative()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D680))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(render_truncated_body_title(palette).child("그룹 대화 만들기"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .id("room-back-picker")
                                    .flex_shrink_0()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg2))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.state.mode = AddBotModalMode::Picker;
                                        this.switch_field(AddBotField::Search, window, cx);
                                    }))
                                    .child("봇 고르기"),
                            )
                            .child(
                                div()
                                    .id("add-room-close")
                                    .flex_shrink_0()
                                    .px(px(space::S2U))
                                    .py(px(space::S1U))
                                    .rounded(px(radius::legacy::R6))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_close_header())
                                    .child("✕"),
                            ),
                    ),
            )
            .child(scroll)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_end()
                    .gap(px(space::S2U))
                    .pt(px(space::S2U))
                    .child(
                        div()
                            .id("add-room-submit")
                            .flex_shrink_0()
                            .px(px(space::S3_5U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::legacy::R8))
                            .bg(action_bg)
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .whitespace_nowrap()
                            .when(can_submit, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_room(cx);
                                }))
                            })
                            .child(submit_label),
                    ),
            )
    }
}

fn render_bundle_row(
    title: &str,
    detail: &str,
    status_label: &str,
    status_hex: u32,
    palette: &'static ThemePalette,
    with_top_border: bool,
) -> gpui::Div {
    div()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .when(with_top_border, |d| {
            d.border_t_1().border_color(rgba(palette.line))
        })
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg2))
                        .child(title.to_string()),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg4))
                            .child(detail.to_string()),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(status_hex))
                .whitespace_nowrap()
                .child(status_label.to_string()),
        )
}

impl Render for AddBotModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let submitting = match self.state.mode {
            AddBotModalMode::ImportPack => self.state.import_state.committing,
            AddBotModalMode::Picker
            | AddBotModalMode::CreateForm
            | AddBotModalMode::EditInstructions
            | AddBotModalMode::EditSubagents
            | AddBotModalMode::CreateRoom => self.state.submitting,
        };
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        match self.state.mode {
            AddBotModalMode::Picker => {
                self.render_picker_view(caret_visible, palette, window.viewport_size().height, cx)
            }
            AddBotModalMode::CreateForm => self.render_create_form(
                caret_visible,
                window.viewport_size().width.into(),
                palette,
                cx,
            ),
            AddBotModalMode::EditInstructions => {
                self.render_edit_instructions(caret_visible, palette, cx)
            }
            AddBotModalMode::EditSubagents => {
                self.render_edit_subagents(caret_visible, palette, cx)
            }
            AddBotModalMode::ImportPack => {
                self.render_import_pack_view(is_focused, caret_visible, palette, cx)
            }
            AddBotModalMode::CreateRoom => {
                self.render_create_room_view(is_focused, caret_visible, palette, cx)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_valid_server_slug(slug: &str) -> bool {
        let bytes = slug.as_bytes();
        if bytes.len() < 2 || bytes.len() > 31 {
            return false;
        }
        let first = bytes[0];
        if !first.is_ascii_lowercase() && !first.is_ascii_digit() {
            return false;
        }
        bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    }

    #[test]
    fn add_bot_modal_state_validates_required_name_and_defaults_role() {
        let mut state = AddBotModalState::default();
        state.set_registry(ProviderRegistry::new(vec![ProviderDescriptorDto {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            ..Default::default()
        }]));
        assert_eq!(state.mode, AddBotModalMode::Picker);
        state.open_blank_form();
        assert_eq!(state.mode, AddBotModalMode::CreateForm);
        assert!(state.build_request().is_err());

        state
            .name_composer
            .replace_text_in_range(None, "내 리서치 봇");
        let req = state.build_request().expect("valid request");
        assert_eq!(req.display_name, "내 리서치 봇");
        assert_eq!(req.role, DEFAULT_BOT_ROLE);
        assert_eq!(req.kind, "specialist");
        assert_eq!(req.autonomy_level, 0);
        assert_eq!(req.exec_host_id.as_deref(), Some("local"));
        assert_eq!(req.agent_harness.as_deref(), Some("claude"));
        assert_eq!(req.execution_mode.as_deref(), Some("single_pass"));
        assert!(req.instructions_md.is_none());
        assert!(
            is_valid_server_slug(&req.slug),
            "invalid slug: {}",
            req.slug
        );
    }

    #[test]
    fn writing_editor_gallery_and_quick_preset_match_the_builtin_catalog() {
        let catalog: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../server-rs/crates/af-desk-server/src/routes_batch3/bot_templates_catalog.json"
        )).expect("builtin catalog");
        let entry = catalog["templates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["listing"]["templateId"] == "writing-editor")
            .unwrap();
        let mut state = AddBotModalState {
            selected_category: PickerCategory::PlanningDocs,
            ..Default::default()
        };
        state.search_composer.replace_text_in_range(None, "퇴고");
        let tpl = state
            .filtered_templates()
            .into_iter()
            .find(|tpl| tpl.id == "writing-editor")
            .unwrap();
        assert_eq!(entry["listing"]["titleKo"], tpl.title);
        assert_eq!(entry["instructionsMd"], tpl.default_instructions);
        assert_eq!(
            entry["listing"]["bundledSkills"][0]["skillId"],
            tpl.bundle_items[0].detail
        );
        assert_eq!(
            entry["listing"]["bundledSkills"][1]["skillId"],
            tpl.bundle_items[1].detail
        );
        assert_eq!(tpl.bundle_items[1].status, BundleItemStatus::Included);
        assert_eq!(
            entry["listing"]["defaultTriggers"][0]["whenKo"],
            tpl.bundle_items[2].title
        );
        assert_eq!(tpl.bundle_items[0].status, BundleItemStatus::Included);
        state.apply_template(tpl);
        let index = BOT_QUICK_PRESETS
            .iter()
            .position(|p| p.slug_base == tpl.id)
            .unwrap();
        let mut quick = AddBotModalState::default();
        quick.apply_preset(index);
        for mut form in [state, quick] {
            let request = form.build_request().expect("writing editor");
            assert_eq!(request.display_name, "글쓰기");
            assert_eq!(entry["listing"]["summaryKo"], request.role);
            assert_eq!(request.origin_template_id.as_deref(), Some(tpl.id));
            assert_eq!(request.write_mode.as_deref(), Some("read_only"));
            assert_eq!(request.autonomy_level, 0);
            assert_eq!(request.execution_mode.as_deref(), Some("single_pass"));
            assert_eq!(
                request.instructions_md.as_deref(),
                Some(tpl.default_instructions)
            );
            assert_eq!(
                resolve_latest_template_instructions(&request.slug, Some(tpl.id), "내 편집자"),
                Some(tpl.default_instructions)
            );
        }
    }

    #[test]
    fn quick_presets_populate_korean_fields_and_valid_slugs() {
        assert_eq!(BOT_QUICK_PRESETS.len(), 20);
        for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
            let mut state = AddBotModalState::default();
            state.apply_preset(idx);
            state.approval_tier = ApprovalTier::DraftOnly;
            let req = state.build_request().expect("preset request");
            assert_eq!(req.display_name, preset.display_name);
            assert_eq!(req.role, preset.role);
            assert_eq!(req.autonomy_level, 1);
            assert_eq!(req.execution_mode.as_deref(), Some(preset.execution_mode));
            assert!(
                !preset.default_instructions.trim().is_empty(),
                "preset {} must define default_instructions",
                preset.slug_base
            );
            assert_eq!(
                req.instructions_md.as_deref(),
                Some(preset.default_instructions)
            );
            assert!(
                is_valid_server_slug(&req.slug),
                "invalid slug: {}",
                req.slug
            );
            assert!(req.slug.starts_with(preset.slug_base));
        }
    }

    #[test]
    fn deep_drill_prefills_the_exact_prompt_and_allows_overrides() {
        let mut state = AddBotModalState::default();
        state.apply_preset(0);
        let request = state.build_request().expect("deep drill request");
        assert_eq!(BOT_QUICK_PRESETS[0].slug_base, "deep-drill");
        assert_eq!(request.slug, "deep-drill");
        assert_eq!(request.display_name, "딥 드릴");
        assert_eq!(
            request.role,
            "4가지 전문가 분석 프레임으로 프롬프트를 심화·재작성하고 자동 실행까지 완수합니다."
        );
        assert_eq!(
            request.execution_mode.as_deref(),
            Some("rewrite_and_execute")
        );
        assert_eq!(
            request.instructions_md.as_deref(),
            Some(concat!(
                "주제와 무관하게 깊은 탐구와 자동 실행을 수행할 때 아래 4단계 분석 후 프롬프트를 재작성해 즉시 실행하세요.\n\n",
                "I want a deeper version of this task, not a bigger one. Before rewriting it: ",
                "(1) say what a top professional in this field would do here that I'm not asking for; ",
                "(2) name the rawest material they would start from instead of what has already been digested for me; ",
                "(3) name the specific methods and tools they would use; ",
                "(4) say what, other than you or me, would show the result is right. ",
                "Then rewrite my prompt to ask for exactly that.\n\n",
                "반드시 <rewritten_prompt>...</rewritten_prompt> 태그 안에 실행 가능한 최종 프롬프트를 작성하세요."
            ))
        );

        state.active_field = AddBotField::Instructions;
        state.active_composer_mut().select_all();
        state
            .active_composer_mut()
            .replace_text_in_range(None, "출처를 확인하세요.\n근거를 첨부하세요.");
        state.execution_mode = BotExecutionMode::SinglePass;
        let edited = state.build_request().expect("edited request");
        assert_eq!(
            edited.instructions_md.as_deref(),
            Some("출처를 확인하세요.\n근거를 첨부하세요.")
        );
        assert_eq!(edited.execution_mode.as_deref(), Some("single_pass"));

        state.apply_preset(1);
        let standard = state.build_request().expect("standard preset request");
        assert_eq!(standard.execution_mode.as_deref(), Some("single_pass"));
        assert_eq!(
            standard.instructions_md.as_deref(),
            Some(CODING_LEAD_DEFAULT_INSTRUCTIONS)
        );
        state.active_field = AddBotField::Instructions;
        state.active_composer_mut().clear();
        let cleared = state.build_request().expect("cleared instructions request");
        assert!(cleared.instructions_md.is_none());
    }

    #[test]
    fn generate_bot_slug_handles_korean_long_and_ascii_names() {
        for slug in [
            generate_bot_slug("한글 전용 봇", None, 0x1234),
            generate_bot_slug("My Very Long Custom Bot Display Name 2026!!!", None, 0xABCD),
            generate_bot_slug("qa", Some("incident-ops"), 0x00FF),
        ] {
            assert!(is_valid_server_slug(&slug), "invalid slug: {slug}");
        }
    }

    #[test]
    fn picker_filters_my_bots_and_templates_and_detects_duplicates() {
        let mut state = AddBotModalState::default();
        state.set_existing_bots(vec![PickerBotEntry {
            bot_id: "bot-1".to_string(),
            slug: "bot-1".to_string(),
            name: "PR 리뷰".to_string(),
            role: "PR을 리뷰합니다".to_string(),
            avatar_seed: None,
            origin_template_id: Some("pr_review".to_string()),
            state: "active".to_string(),
            autonomy_level: 0,
            exec_host_id: Some("local".to_string()),
            provider_badge: Some("Codex · gpt-5.4".to_string()),
            active_runs: vec![PickerBotRunEntry {
                title: "PR #42 확인".to_string(),
                state_label: "진행 중".to_string(),
                running: true,
            }],
            last_message: Some(PickerBotMessageEntry {
                preview: "두 건 확인했습니다.".to_string(),
                timestamp_label: "2분 전".to_string(),
            }),
        }]);

        let pr_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == "pr_review")
            .expect("pr_review template");
        assert_eq!(
            state
                .matching_existing_bot(pr_tpl)
                .map(|b| b.bot_id.as_str()),
            Some("bot-1")
        );

        state.selected_category = PickerCategory::MyBots;
        assert_eq!(state.filtered_existing_bots().len(), 1);
        assert!(state.filtered_templates().is_empty());

        state.selected_category = PickerCategory::All;
        state.search_composer.replace_text_in_range(None, "릴리스");
        assert!(state.filtered_existing_bots().is_empty());
        assert!(
            state
                .filtered_templates()
                .iter()
                .any(|t| t.id == "release_notes")
        );
    }

    #[test]
    fn applying_template_locks_safe_tier_and_populates_four_input_form() {
        let mut state = AddBotModalState::default();
        let pr_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == "pr_review")
            .expect("pr_review");
        state.apply_template(pr_tpl);
        assert_eq!(state.mode, AddBotModalMode::CreateForm);
        assert!(state.lock_safe_tier);
        assert!(!state.selected_template_badge_chips.is_empty());

        state.approval_tier = ApprovalTier::AskDangerousOnly;
        let req = state.build_request().expect("template create request");
        assert_eq!(req.autonomy_level, 0);
        assert_eq!(req.origin_template_id.as_deref(), Some("pr_review"));
    }

    #[test]
    fn browser_capability_toggles_emit_read_and_interact_only_when_enabled() {
        let mut state = AddBotModalState::default();
        state
            .name_composer
            .replace_text_in_range(None, "브라우저 봇");
        let disabled_req = state.build_request().expect("valid");
        assert!(disabled_req.capabilities.is_none());

        state.browser_enabled = true;
        state.browser_interact = true;
        let enabled_req = state.build_request().expect("valid");
        let caps = enabled_req.capabilities.expect("capabilities");
        assert_eq!(caps.len(), 2);
        assert_eq!(caps[0].capability, "browser.read");
        assert_eq!(caps[1].capability, "browser.interact");

        state.reset();
        assert!(!state.browser_enabled);
        assert!(!state.browser_interact);
    }

    #[test]
    fn avatar_preset_and_custom_seed_emit_and_reset_cleanly() {
        let mut state = AddBotModalState::default();
        assert_eq!(state.selected_avatar_preset, 1);
        assert_eq!(state.effective_avatar_seed(), "preset:1");

        state.name_composer.replace_text_in_range(None, "아바타 봇");
        let default_req = state.build_request().expect("valid default avatar");
        assert_eq!(default_req.avatar_seed.as_deref(), Some("preset:1"));

        state.selected_avatar_preset = 4;
        assert_eq!(state.effective_avatar_seed(), "preset:4");
        let preset_req = state.build_request().expect("valid preset avatar");
        assert_eq!(preset_req.avatar_seed.as_deref(), Some("preset:4"));

        for i in 0..16 {
            state.custom_avatar_seed = Some("img:0123456789ab.png".into());
            state.select_avatar_preset(i);
            assert_eq!(
                state.build_request().unwrap().avatar_seed,
                Some(format!("preset:{i}"))
            );
        }
        state.submitting = true;
        state.select_avatar_preset(0);
        assert_eq!(state.effective_avatar_seed(), "preset:15");
        state.submitting = false;

        state.custom_avatar_seed = Some("img:0123456789ab.png".to_string());
        assert_eq!(state.effective_avatar_seed(), "img:0123456789ab.png");
        let custom_req = state.build_request().expect("valid custom avatar");
        assert_eq!(
            custom_req.avatar_seed.as_deref(),
            Some("img:0123456789ab.png")
        );

        state.reset();
        assert_eq!(state.selected_avatar_preset, 1);
        assert!(state.custom_avatar_seed.is_none());
        assert!(state.custom_avatar_preview.is_none());
        assert_eq!(state.effective_avatar_seed(), "preset:1");
    }

    #[test]
    fn picker_category_coding_role_hint_guides_to_project_chat_and_curated_pack() {
        let hint = PickerCategory::Coding
            .role_hint()
            .expect("coding category should expose role guidance");
        assert!(hint.primary.contains("프로젝트 대화"));
        assert!(hint.secondary.contains("큐레이션 팩"));
        assert_eq!(hint.curated_cta, "큐레이션 팩에서 코딩 봇 보기");

        for category in PickerCategory::ALL {
            if category != PickerCategory::Coding {
                assert_eq!(
                    category.role_hint(),
                    None,
                    "non-coding category {category:?} should not expose coding role hint"
                );
            }
        }
    }

    #[test]
    fn create_room_presets_modes_and_member_order_build_valid_requests() {
        let mut state = AddBotModalState::default();
        state.set_existing_bots(vec![
            PickerBotEntry {
                bot_id: "bot-a".to_string(),
                slug: "bot-a".to_string(),
                name: "조사봇".to_string(),
                role: "조사".to_string(),
                avatar_seed: None,
                origin_template_id: None,
                state: "active".to_string(),
                autonomy_level: 0,
                exec_host_id: None,
                provider_badge: Some("Codex · gpt-5.4".to_string()),
                active_runs: vec![],
                last_message: None,
            },
            PickerBotEntry {
                bot_id: "bot-b".to_string(),
                slug: "bot-b".to_string(),
                name: "코딩봇".to_string(),
                role: "코딩".to_string(),
                avatar_seed: None,
                origin_template_id: None,
                state: "active".to_string(),
                autonomy_level: 0,
                exec_host_id: None,
                provider_badge: Some("Claude · claude-opus-4-6".to_string()),
                active_runs: vec![],
                last_message: None,
            },
        ]);

        state.open_create_room();
        assert_eq!(state.mode, AddBotModalMode::CreateRoom);
        assert_eq!(state.room_member_ids, vec!["bot-a", "bot-b"]);
        assert!(state.build_room_request().is_err());

        state.apply_room_preset(0);
        assert_eq!(state.room_mode, RoomMode::Pipeline);
        let req_pipe = state.build_room_request().expect("pipeline room");
        assert_eq!(req_pipe.mode, "pipeline");
        assert_eq!(req_pipe.max_hops, Some(6));
        assert_eq!(req_pipe.member_bot_ids, vec!["bot-a", "bot-b"]);

        let standup_idx = ROOM_PRESET_STARTERS
            .iter()
            .position(|p| p.mode == RoomMode::Standup)
            .expect("standup preset");
        state.apply_room_preset(standup_idx);
        assert_eq!(state.room_mode, RoomMode::Standup);
        state.toggle_room_member("bot-a");
        assert_eq!(state.room_member_ids, vec!["bot-b"]);
        state.toggle_room_member("bot-a");
        assert_eq!(state.room_member_ids, vec!["bot-b", "bot-a"]);

        let req_standup = state.build_room_request().expect("standup room");
        assert_eq!(req_standup.mode, "standup");
        assert_eq!(req_standup.max_hops, None);
        assert_eq!(req_standup.member_bot_ids, vec!["bot-b", "bot-a"]);

        state.room_mode = RoomMode::Coordinator;
        let req_coord = state.build_room_request().expect("coordinator room");
        assert_eq!(req_coord.mode, "coordinator");
        assert_eq!(req_coord.max_hops, Some(4));
    }

    #[test]
    fn five_team_room_presets_build_provision_plans_with_zero_existing_bots() {
        assert_eq!(ROOM_PRESET_STARTERS.len(), 9);

        let expected_titles = [
            (
                "신사업·기능 검증 파이프라인",
                RoomMode::Pipeline,
                Some(6),
                1usize,
                3usize,
            ),
            (
                "아이디어 → PRD → 구현 리뷰 파이프라인",
                RoomMode::Pipeline,
                Some(6),
                0,
                3,
            ),
            (
                "UI/UX 시안 교차 고도화 루프",
                RoomMode::Pipeline,
                Some(6),
                0,
                2,
            ),
            (
                "고객 피드백 → 우선순위 → 릴리스 기획 회의",
                RoomMode::Standup,
                None,
                0,
                3,
            ),
            (
                "런칭 전 최종 점검실 (Go / No-Go)",
                RoomMode::Standup,
                None,
                0,
                3,
            ),
            (
                "아이템 발굴 → PRD → 심플 앱/웹 빌드",
                RoomMode::Pipeline,
                Some(6),
                1,
                4,
            ),
        ];

        let make_preset_desc =
            |id: &str, display_name: &str| desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: Vec::new(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback: true,
                    af_coding_delegation: true,
                    read_only: true,
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            };
        let preset_registry = ProviderRegistry::new(vec![
            make_preset_desc("claude", "Claude"),
            make_preset_desc("codex", "Codex"),
        ]);

        let mut zero_provider_state = AddBotModalState::default();
        zero_provider_state.open_create_room();
        zero_provider_state.apply_room_preset(0);
        assert!(zero_provider_state.build_room_provision_plan().is_err());

        for (idx, (title, mode, max_hops, helper_len, member_len)) in
            expected_titles.iter().enumerate()
        {
            let mut state = AddBotModalState::default();
            state.set_registry(preset_registry.clone());
            assert!(state.existing_bots.is_empty());
            state.open_create_room();
            assert!(state.room_member_ids.is_empty());
            assert!(state.active_team_preset().is_none());

            state.apply_room_preset(idx);
            let preset = state.active_team_preset().expect("team preset active");
            assert_eq!(preset.title, *title);
            assert_eq!(state.room_mode, *mode);

            let plan = state
                .build_room_provision_plan()
                .expect("zero-bot provision plan should succeed");
            assert_eq!(plan.room_name, *title);
            assert_eq!(plan.mode, *mode);
            assert_eq!(plan.max_hops, *max_hops);
            assert!(plan.starter_prompt.is_some());
            assert_eq!(plan.helper_bots.len(), *helper_len);
            assert_eq!(plan.member_bots.len(), *member_len);

            for bot in plan.helper_bots.iter().chain(plan.member_bots.iter()) {
                assert!(
                    is_valid_server_slug(&bot.slug_base),
                    "invalid slug_base {} for {}",
                    bot.slug_base,
                    bot.display_name
                );
                assert!(
                    matches!(bot.agent_harness.as_str(), "claude" | "codex"),
                    "unexpected harness {} for {}",
                    bot.agent_harness,
                    bot.display_name
                );
                assert!(!bot.role.trim().is_empty());
                assert!(!bot.instructions_md.trim().is_empty());
            }
        }

        let mut state = AddBotModalState::default();
        state.set_registry(preset_registry);
        state.open_create_room();
        state.apply_room_preset(0);
        let plan_0 = state.build_room_provision_plan().expect("preset 0");
        assert_eq!(plan_0.helper_bots[0].display_name, "딥 드릴");
        assert_eq!(plan_0.helper_bots[0].agent_harness, "claude");
        let member_names_0: Vec<&str> = plan_0
            .member_bots
            .iter()
            .map(|b| b.display_name.as_str())
            .collect();
        assert_eq!(
            member_names_0,
            vec!["시장조사 봇", "레드팀 검증 봇", "UI 디자인 봇"]
        );
        assert_eq!(plan_0.member_bots[0].agent_harness, "claude");
        assert_eq!(plan_0.member_bots[1].agent_harness, "codex");
        assert_eq!(plan_0.member_bots[2].agent_harness, "claude");

        state.apply_room_preset(1);
        let plan_1 = state.build_room_provision_plan().expect("preset 1");
        assert_eq!(
            plan_1
                .member_bots
                .iter()
                .map(|b| (b.display_name.as_str(), b.agent_harness.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("스펙 초안 봇", "claude"),
                ("아키텍처·보안 비평 봇", "claude"),
                ("구현·태스크 분해 봇", "codex"),
            ]
        );

        state.apply_room_preset(2);
        let plan_2 = state.build_room_provision_plan().expect("preset 2");
        assert_eq!(
            plan_2
                .member_bots
                .iter()
                .map(|b| (b.display_name.as_str(), b.agent_harness.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("UI 디자인 봇", "claude"),
                ("사용성·접근성 비평 봇", "codex"),
            ]
        );

        state.apply_room_preset(3);
        let plan_3 = state.build_room_provision_plan().expect("preset 3");
        assert_eq!(
            plan_3
                .member_bots
                .iter()
                .map(|b| (b.display_name.as_str(), b.agent_harness.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("피드백 요약 봇", "claude"),
                ("지원·버그 분류 봇", "claude"),
                ("제품 전략(PM) 봇", "claude"),
            ]
        );

        state.apply_room_preset(4);
        let plan_4 = state.build_room_provision_plan().expect("preset 4");
        assert_eq!(
            plan_4
                .member_bots
                .iter()
                .map(|b| (b.display_name.as_str(), b.agent_harness.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("QA 검증 봇", "claude"),
                ("보안·운영 리스크 봇", "codex"),
                ("출시 판정(PM) 봇", "claude"),
            ]
        );

        let three_provider_registry = ProviderRegistry::new(vec![
            make_preset_desc("claude", "Claude"),
            make_preset_desc("codex", "Codex"),
            make_preset_desc("agy", "AGY"),
        ]);
        state.set_registry(three_provider_registry);
        state.apply_room_preset(5);
        let plan_5 = state
            .build_room_provision_plan()
            .expect("idea-to-mvp team preset");
        assert_eq!(
            plan_5
                .member_bots
                .iter()
                .map(|b| (b.display_name.as_str(), b.agent_harness.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("아이템 발굴 봇", "claude"),
                ("심플 MVP 기획 봇", "agy"),
                ("심플 앱/웹 빌더 봇", "codex"),
                ("QA·출시 검증 봇", "claude"),
            ]
        );

        state.apply_room_preset(6);
        assert!(state.active_team_preset().is_none());
        assert!(state.build_room_provision_plan().is_err());
    }

    #[test]
    fn preset_bot_matching_reuses_existing_by_display_name_and_skips_archived() {
        let mut state = AddBotModalState::default();
        state.set_existing_bots(vec![
            picker_bot("b-dd", "deep-drill", "딥 드릴", "active"),
            picker_bot("b-ui-old", "ui-design", "UI 디자인", "active"),
            picker_bot(
                "b-ui-arch",
                "ui-design-bot-arch",
                "UI 디자인 봇",
                "archived",
            ),
            picker_bot("b-ui-bot", "ui-design-bot", "UI 디자인 봇", "active"),
            picker_bot("b-qa", "qa-verifier", "QA 검증 봇", "idle"),
        ]);

        assert!(state.has_existing_bot_for_preset("딥 드릴"));
        assert!(state.has_existing_bot_for_preset("딥드릴"));
        assert!(state.has_existing_bot_for_preset("UI 디자인 봇"));
        assert!(state.has_existing_bot_for_preset("ui디자인봇"));
        assert!(state.has_existing_bot_for_preset("QA 검증 봇"));
        assert!(!state.has_existing_bot_for_preset("시장조사 봇"));
        assert!(!state.has_existing_bot_for_preset("레드팀 검증 봇"));

        let matched_ui = match_existing_bot_id(
            state
                .existing_bots
                .iter()
                .map(|b| (b.bot_id.as_str(), b.name.as_str(), b.state.as_str())),
            "UI 디자인 봇",
        );
        assert_eq!(matched_ui.as_deref(), Some("b-ui-bot"));

        let matched_only_ui_design =
            match_existing_bot_id([("b-ui-old", "UI 디자인", "active")], "UI 디자인 봇");
        assert_eq!(matched_only_ui_design, None);

        let slug = next_available_slug_from_strs(
            "ui-design-bot",
            state.existing_bots.iter().map(|b| b.slug.as_str()),
        );
        assert_eq!(slug, "ui-design-bot-2");
        assert!(is_valid_server_slug(&slug));
    }

    fn picker_bot(bot_id: &str, slug: &str, name: &str, state: &str) -> PickerBotEntry {
        PickerBotEntry {
            bot_id: bot_id.to_string(),
            slug: slug.to_string(),
            name: name.to_string(),
            role: "역할".to_string(),
            avatar_seed: None,
            origin_template_id: None,
            state: state.to_string(),
            autonomy_level: 0,
            exec_host_id: Some("local".to_string()),
            provider_badge: None,
            active_runs: Vec::new(),
            last_message: None,
        }
    }

    #[test]
    fn duplicate_bot_presets_and_templates_auto_number_and_preserve_custom_renames() {
        let mut state = AddBotModalState::default();
        state.apply_preset(0);
        assert_eq!(state.name_composer.text(), "딥 드릴");
        let first = state.build_request().expect("first deep drill");
        assert_eq!(first.display_name, "딥 드릴");
        assert_eq!(first.slug, "deep-drill");

        state.set_existing_bots(vec![picker_bot("b1", "deep-drill", "딥 드릴", "active")]);
        state.apply_preset(0);
        assert_eq!(state.name_composer.text(), "딥 드릴 2");
        let second = state.build_request().expect("second deep drill");
        assert_eq!(second.display_name, "딥 드릴 2");
        assert_eq!(second.slug, "deep-drill-2");

        state.set_existing_bots(vec![
            picker_bot("b1", "deep-drill", "딥 드릴", "active"),
            picker_bot("b2", "deep-drill-2", "딥 드릴 2", "active"),
        ]);
        state.apply_preset(0);
        assert_eq!(state.name_composer.text(), "딥 드릴 3");
        let third = state.build_request().expect("third deep drill");
        assert_eq!(third.display_name, "딥 드릴 3");
        assert_eq!(third.slug, "deep-drill-3");

        state.apply_preset(0);
        state.name_composer.clear();
        state
            .name_composer
            .replace_text_in_range(None, "내 디자인 봇");
        let renamed = state.build_request().expect("custom rename");
        assert_eq!(renamed.display_name, "내 디자인 봇");
        assert_eq!(renamed.slug, "deep-drill-3");

        state.apply_preset(0);
        state.name_composer.clear();
        state.name_composer.replace_text_in_range(None, "딥 드릴");
        let manual_dup = state
            .build_request()
            .expect("manual duplicate auto-numbered");
        assert_eq!(manual_dup.display_name, "딥 드릴 3");
        assert_eq!(manual_dup.slug, "deep-drill-3");
        assert!(is_valid_server_slug(&manual_dup.slug));

        state.set_existing_bots(vec![picker_bot(
            "b-arch",
            "coding-lead",
            "코딩",
            "archived",
        )]);
        state.apply_preset(1);
        assert_eq!(state.name_composer.text(), "코딩");
        let after_archived = state.build_request().expect("after archived");
        assert_eq!(after_archived.display_name, "코딩");
        assert_eq!(after_archived.slug, "coding-lead-2");

        let pr_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == "pr_review")
            .expect("pr_review template");
        state.set_existing_bots(vec![picker_bot(
            "b-pr",
            "pr-review",
            pr_tpl.title,
            "active",
        )]);
        state.apply_template(pr_tpl);
        assert_eq!(state.name_composer.text(), format!("{} 2", pr_tpl.title));
        let tpl_second = state.build_request().expect("second template bot");
        assert_eq!(tpl_second.display_name, format!("{} 2", pr_tpl.title));
        assert_eq!(tpl_second.slug, "pr-review-2");
    }

    #[test]
    fn curated_templates_and_presets_cover_all_six_categories_with_unique_ids_and_clean_copy() {
        use std::collections::HashSet;

        assert_eq!(PickerCategory::TEMPLATE_GROUPS.len(), 6);
        assert_eq!(BOT_TEMPLATES.len(), 36);

        let expected_curated: [(&str, PickerCategory, Option<bool>); 36] = [
            ("PR 리뷰", PickerCategory::Coding, None),
            ("버그 조사", PickerCategory::Coding, None),
            ("의존성 업데이트", PickerCategory::Coding, None),
            ("검토 안 된 에이전트 작업", PickerCategory::Coding, None),
            ("워크스페이스 정리", PickerCategory::Coding, None),
            ("보안 점검", PickerCategory::Coding, None),
            ("릴리즈 준비 상태", PickerCategory::ReleasesCi, None),
            ("QA 검증", PickerCategory::ReleasesCi, Some(false)),
            ("릴리즈 노트", PickerCategory::ReleasesCi, None),
            ("CI 실패", PickerCategory::ReleasesCi, Some(true)),
            ("배포 모니터링", PickerCategory::ReleasesCi, Some(true)),
            ("지원 분류", PickerCategory::SupportTriage, None),
            ("피드백 요약", PickerCategory::SupportTriage, None),
            ("버그 리포트 접수", PickerCategory::SupportTriage, None),
            ("GitHub 이슈 분류", PickerCategory::SupportTriage, None),
            ("프로젝트 브리핑", PickerCategory::PlanningDocs, None),
            ("문서 관리", PickerCategory::PlanningDocs, None),
            ("스펙 초안 작성", PickerCategory::PlanningDocs, None),
            ("백로그 정리", PickerCategory::PlanningDocs, None),
            ("UI 디자인", PickerCategory::PlanningDocs, Some(false)),
            ("시장조사", PickerCategory::PlanningDocs, Some(false)),
            ("장애 기록", PickerCategory::Ops, None),
            ("온콜 인수인계", PickerCategory::Ops, Some(true)),
            ("답장할 항목", PickerCategory::Personal, None),
            ("데일리 스탠드업 노트", PickerCategory::Personal, None),
            ("이메일 요약", PickerCategory::Personal, None),
            ("미팅 준비", PickerCategory::Personal, None),
            (
                "고객 세그먼트 분석",
                PickerCategory::PlanningDocs,
                Some(false),
            ),
            ("비용·토큰 최적화", PickerCategory::Ops, Some(false)),
            ("회귀 테스트 수호", PickerCategory::ReleasesCi, Some(false)),
            (
                "지식·메모리 큐레이터",
                PickerCategory::Personal,
                Some(false),
            ),
            ("코드 단순화 감사", PickerCategory::Coding, Some(false)),
            ("코드 정원사", PickerCategory::Coding, Some(false)),
            (
                "기획·의사결정 검증",
                PickerCategory::PlanningDocs,
                Some(false),
            ),
            ("경쟁 레포 감시", PickerCategory::PlanningDocs, Some(false)),
            ("글쓰기", PickerCategory::PlanningDocs, Some(false)),
        ];

        let mut seen_ids = HashSet::new();
        let mut seen_titles = HashSet::new();
        let mut seen_slugs = HashSet::new();

        for tpl in BOT_TEMPLATES {
            assert!(seen_ids.insert(tpl.id), "duplicate template id: {}", tpl.id);
            assert!(
                seen_titles.insert(tpl.title),
                "duplicate template title: {}",
                tpl.title
            );
            let slug = next_available_slug(tpl.id, &[]);
            assert!(
                is_valid_server_slug(&slug),
                "invalid template slug {slug} for {}",
                tpl.id
            );
            assert!(
                seen_slugs.insert(slug.clone()),
                "duplicate derived slug {slug} for {}",
                tpl.id
            );
        }

        for (title, category, expected_setup) in expected_curated {
            let tpl = BOT_TEMPLATES
                .iter()
                .find(|t| t.title == title)
                .unwrap_or_else(|| panic!("missing expected template: {title}"));
            assert_eq!(tpl.category, category, "wrong category for {title}");
            if let Some(needs_setup) = expected_setup {
                assert_eq!(
                    tpl.needs_setup, needs_setup,
                    "unexpected needs_setup for {title}"
                );
            }
        }

        assert!(
            BOT_QUICK_PRESETS
                .iter()
                .any(|p| p.slug_base == DEEP_DRILL_SLUG && p.display_name == "딥 드릴")
        );
        assert!(
            BOT_QUICK_PRESETS
                .iter()
                .any(|p| p.slug_base == UI_DESIGN_SLUG && p.display_name == "UI 디자인")
        );
        assert!(
            BOT_QUICK_PRESETS
                .iter()
                .any(|p| p.slug_base == QA_VERIFIER_SLUG && p.display_name == "QA 검증")
        );
        assert!(
            BOT_QUICK_PRESETS
                .iter()
                .any(|p| p.slug_base == MARKET_RESEARCH_SLUG && p.display_name == "시장조사")
        );
        assert!(
            BOT_QUICK_PRESETS
                .iter()
                .any(|p| p.slug_base == CODEBASE_GARDENER_SLUG && p.display_name == "코드 정원사")
        );
        let mut preset_slugs = HashSet::new();
        for preset in BOT_QUICK_PRESETS {
            assert!(
                preset_slugs.insert(preset.slug_base),
                "duplicate preset slug_base: {}",
                preset.slug_base
            );
            assert!(
                is_valid_server_slug(preset.slug_base),
                "invalid preset slug_base: {}",
                preset.slug_base
            );
        }

        let forbidden_terms: Vec<String> = [
            ("or", "ca"),
            ("open", "bot"),
            ("open", "claw"),
            ("her", "mes"),
            ("code", "den"),
            ("eg", "o"),
            ("open", "design"),
            ("open-", "design"),
        ]
        .into_iter()
        .map(|(head, tail)| format!("{head}{tail}"))
        .collect();
        let assert_clean = |field: &str, text: &str| {
            let lower = text.to_lowercase();
            for term in &forbidden_terms {
                assert!(
                    !lower.contains(term.as_str()),
                    "forbidden external reference '{term}' found in {field}: {text}"
                );
            }
        };

        for category in PickerCategory::ALL {
            assert_clean("category.label", category.label());
            if let Some(hint) = category.role_hint() {
                assert_clean("role_hint.primary", hint.primary);
                assert_clean("role_hint.secondary", hint.secondary);
                assert_clean("role_hint.curated_cta", hint.curated_cta);
            }
        }
        for preset in BOT_QUICK_PRESETS {
            assert_clean("preset.slug_base", preset.slug_base);
            assert_clean("preset.display_name", preset.display_name);
            assert_clean("preset.role", preset.role);
            assert_clean("preset.default_instructions", preset.default_instructions);
        }
        for tpl in BOT_TEMPLATES {
            assert_clean("tpl.id", tpl.id);
            for alias in tpl.aliases {
                assert_clean("tpl.alias", alias);
            }
            assert_clean("tpl.title", tpl.title);
            assert_clean("tpl.role", tpl.role);
            assert_clean("tpl.summary", tpl.summary);
            assert!(
                !tpl.default_instructions.trim().is_empty(),
                "template {} must have non-empty default_instructions",
                tpl.id
            );
            assert_clean("tpl.default_instructions", tpl.default_instructions);
            assert_clean("tpl.sample_message", tpl.sample_message);
            assert_clean("tpl.sample_note", tpl.sample_note);
            for item in tpl.bundle_items {
                assert_clean("bundle.title", item.title);
                assert_clean("bundle.detail", item.detail);
            }
        }
        for starter in &ROOM_PRESET_STARTERS {
            assert_clean("room_preset.title", starter.title);
            assert_clean("room_preset.description", starter.description);
            assert_clean("room_preset.starter", starter.starter);
            for bot in starter.helper_bots.iter().chain(starter.member_bots.iter()) {
                assert!(
                    !bot.instructions.trim().is_empty(),
                    "room preset bot {} must have non-empty instructions",
                    bot.slug_base
                );
                assert_clean("room_bot.instructions", bot.instructions);
            }
        }
    }

    #[test]
    fn ui_design_bot_preset_and_template_populate_instructions_and_auto_number_duplicates() {
        let mut state = AddBotModalState::default();
        state.apply_preset(UI_DESIGN_PRESET_INDEX);
        let preset_req = state.build_request().expect("ui design preset request");
        assert_eq!(preset_req.display_name, "UI 디자인");
        assert_eq!(preset_req.slug, UI_DESIGN_SLUG);
        assert_eq!(
            preset_req.origin_template_id.as_deref(),
            Some(UI_DESIGN_SLUG)
        );
        assert_eq!(preset_req.execution_mode.as_deref(), Some("single_pass"));
        assert!(is_valid_server_slug(&preset_req.slug));

        let instructions = preset_req
            .instructions_md
            .as_deref()
            .expect("ui design default instructions");
        for required_phrase in [
            "desk/multi-platform-ui-design",
            "platform-token-mapping.md",
            "1280×800",
            "390×844",
            "412×915",
            "393×852",
            "48dp",
            "44pt",
            "W3C DTCG",
            "design-tokens.json",
            "ui-preview-4p.html",
            "WCAG 2.2 AA",
            "Dark",
            "Light",
        ] {
            assert!(
                instructions.contains(required_phrase),
                "UI design instructions missing '{required_phrase}'"
            );
        }
        assert!(!instructions.contains("AgentFlow"));
        assert!(!instructions.contains("Nara"));

        let ui_tpl_check = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == UI_DESIGN_SLUG)
            .expect("ui-design template");
        assert!(ui_tpl_check.bundle_items.iter().any(|item| {
            item.detail == "multi-platform-ui-design" && item.status == BundleItemStatus::Included
        }));

        state.set_existing_bots(vec![picker_bot(
            "b-ui-1",
            "ui-design",
            "UI 디자인",
            "active",
        )]);
        state.apply_preset(UI_DESIGN_PRESET_INDEX);
        assert_eq!(state.name_composer.text(), "UI 디자인 2");
        let second_preset_req = state.build_request().expect("second ui design preset");
        assert_eq!(second_preset_req.display_name, "UI 디자인 2");
        assert_eq!(second_preset_req.slug, "ui-design-2");
        assert!(is_valid_server_slug(&second_preset_req.slug));

        let ui_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == UI_DESIGN_SLUG)
            .expect("ui-design template");
        assert_eq!(
            state
                .matching_existing_bot(ui_tpl)
                .map(|b| b.bot_id.as_str()),
            Some("b-ui-1")
        );

        state.set_existing_bots(vec![
            picker_bot("b-ui-1", "ui-design", "UI 디자인", "active"),
            picker_bot("b-ui-2", "ui-design-2", "UI 디자인 2", "active"),
        ]);
        state.apply_template(ui_tpl);
        assert_eq!(state.name_composer.text(), "UI 디자인 3");
        assert_eq!(
            state.instructions_composer.text(),
            UI_DESIGN_DEFAULT_INSTRUCTIONS
        );
        let third_tpl_req = state.build_request().expect("third ui design template");
        assert_eq!(third_tpl_req.display_name, "UI 디자인 3");
        assert_eq!(third_tpl_req.slug, "ui-design-3");
        assert_eq!(
            third_tpl_req.instructions_md.as_deref(),
            Some(UI_DESIGN_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(third_tpl_req.autonomy_level, 0);

        for new_tpl_id in [
            "unreviewed_agent_work",
            "deploy_monitoring",
            "support_triage",
            "docs_upkeep",
            "oncall_handover",
            "reply_queue",
            "daily_standup",
            "email_digest",
            "meeting_prep",
        ] {
            let tpl = BOT_TEMPLATES
                .iter()
                .find(|t| t.id == new_tpl_id)
                .unwrap_or_else(|| panic!("missing new template {new_tpl_id}"));
            let base_slug = next_available_slug(tpl.id, &[]);
            state.set_existing_bots(vec![picker_bot(
                "b-existing",
                &base_slug,
                tpl.title,
                "active",
            )]);
            state.apply_template(tpl);
            let req = state
                .build_request()
                .expect("duplicate new template request");
            assert_eq!(req.display_name, format!("{} 2", tpl.title));
            assert_eq!(req.slug, format!("{base_slug}-2"));
            assert!(is_valid_server_slug(&req.slug));
        }
    }

    fn sample_provider_account(
        id: &str,
        provider_kind: &str,
        label: &str,
        enabled: bool,
    ) -> ProviderAccountWithStatus {
        use desk_protocol::{
            AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation,
            ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
        };
        ProviderAccountWithStatus {
            account: ProviderAccount {
                id: id.to_string(),
                provider_kind: provider_kind.to_string(),
                label: label.to_string(),
                default_display_number: None,
                display_alias: None,
                auth_generation: None,
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::IsolatedDir,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled,
                priority: 1,
                default_model: None,
                default_effort: None,
                created_at: String::new(),
                updated_at: String::new(),
                archived_at: None,
            },
            status: ProviderAccountStatus {
                account_id: id.to_string(),
                auth_state: AccountAuthState::Ready,
                verification_state: None,
                isolation_status: None,
                identity_source: None,
                identity_subject: None,
                identity_org: None,
                auth_generation: None,
                failure_class: None,
                usage: None,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot::default(),
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::default(),
                error_message: None,
            },
        }
    }

    #[test]
    fn subagent_config_modal_create_and_edit_state_builds_and_hydrates_payloads() {
        let mut state = AddBotModalState::default();
        assert_eq!(state.subagent_mode, SubagentModeChoice::Auto);
        assert_eq!(state.subagent_max_concurrency, 2);
        assert!(state.subagent_failover_on_limit);
        assert!(state.subagent_slots.is_empty());
        assert!(state.providers.is_empty());
        state.add_subagent_slot();
        assert!(state.subagent_slots.is_empty());
        assert!(state.error_message.is_some());
        state.error_message = None;

        let make_desc = |id: &str, display_name: &str, auto_fallback: bool| {
            desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: Vec::new(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback,
                    af_coding_delegation: auto_fallback,
                    read_only: true,
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            }
        };
        state.set_registry(ProviderRegistry::new(vec![
            make_desc("claude", "Claude", true),
            make_desc("codex", "Codex", true),
            make_desc("gemini", "Gemini", true),
        ]));
        assert!(state.providers.iter().any(|p| p.id == "claude"));
        assert!(state.providers.iter().any(|p| p.id == "codex"));
        assert!(state.providers.iter().any(|p| p.id == "gemini"));
        assert!(!state.providers.iter().any(|p| p.id == "opencode"));

        state.sync_accounts(vec![
            sample_provider_account("acct-codex-pro", "codex", "Codex Pro", true),
            sample_provider_account("acct-claude-max", "claude", "Claude Max", true),
            sample_provider_account("acct-disabled", "codex", "Disabled", false),
        ]);

        state.open_blank_form();
        state.name_composer.replace_text_in_range(None, "협업 봇");
        state.set_subagent_mode(SubagentModeChoice::Manual);
        assert_eq!(state.subagent_slots.len(), 1);
        state.set_subagent_slot_harness(0, "codex");
        state.set_subagent_slot_model(0, Some("gpt-5.4".to_string()));
        state.set_subagent_slot_effort(0, Some("xhigh".to_string()));
        state.cycle_subagent_slot_account(0);
        assert_eq!(
            state.subagent_slots[0].account_id.as_deref(),
            Some("acct-codex-pro")
        );
        state.subagent_slots[0]
            .role_composer
            .replace_text_in_range(None, "코드 리뷰");

        state.add_subagent_slot();
        state.add_subagent_slot();
        state.add_subagent_slot();
        assert_eq!(state.subagent_slots.len(), 3);
        state.subagent_max_concurrency = 3;
        state.subagent_failover_on_limit = true;

        let create_req = state.build_request().expect("create request");
        let cfg = create_req.subagent_config.clone().expect("subagentConfig");
        assert_eq!(cfg.mode, "manual");
        assert_eq!(cfg.max_concurrency, 3);
        assert!(cfg.failover_on_limit);
        assert_eq!(cfg.sub_agents.len(), 3);
        assert_eq!(cfg.sub_agents[0].harness, "codex");
        assert_eq!(cfg.sub_agents[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(cfg.sub_agents[0].effort.as_deref(), Some("xhigh"));
        assert_eq!(
            cfg.sub_agents[0].account_id.as_deref(),
            Some("acct-codex-pro")
        );
        assert_eq!(cfg.sub_agents[0].role.as_deref(), Some("코드 리뷰"));

        let payload = serde_json::to_value(&create_req).expect("serialize create");
        assert_eq!(payload["subagentConfig"]["mode"], "manual");
        assert_eq!(payload["subagentConfig"]["maxConcurrency"], 3);
        assert_eq!(payload["subagentConfig"]["failoverOnLimit"], true);
        assert_eq!(payload["subagentConfig"]["subAgents"][0]["effort"], "xhigh");

        let mut edit_state = AddBotModalState::default();
        edit_state.hydrate_for_edit(
            "bot-1".to_string(),
            "기존 봇",
            "역할",
            Some("지침"),
            Some("claude"),
            Some(&cfg),
        );
        assert_eq!(edit_state.editing_bot_id.as_deref(), Some("bot-1"));
        assert_eq!(edit_state.subagent_mode, SubagentModeChoice::Manual);
        assert_eq!(edit_state.subagent_slots.len(), 3);
        assert_eq!(
            edit_state.subagent_slots[0].role_composer.text(),
            "코드 리뷰"
        );

        edit_state.remove_subagent_slot(2);
        edit_state.set_subagent_mode(SubagentModeChoice::Off);
        edit_state.subagent_failover_on_limit = false;
        let patch = edit_state.build_patch_request().expect("patch request");
        let patch_cfg = patch.subagent_config.expect("patch subagent config");
        assert_eq!(patch_cfg.mode, "off");
        assert!(!patch_cfg.failover_on_limit);
        assert_eq!(patch_cfg.sub_agents.len(), 2);

        edit_state.set_subagent_mode(SubagentModeChoice::Manual);
        edit_state.remove_subagent_slot(1);
        edit_state.remove_subagent_slot(0);
        assert!(edit_state.build_patch_request().is_err());
    }

    #[test]
    fn subagent_agy_strips_unsupported_effort_and_resolves_models_across_alias() {
        let mut state = AddBotModalState::default();
        let make_desc = |id: &str,
                         display_name: &str,
                         aliases: &[&str],
                         model_refresh: desk_protocol::ModelRefreshDto,
                         reasoning_effort: bool,
                         auto_fallback: bool| {
            desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: aliases.iter().map(|s| (*s).to_string()).collect(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: model_refresh == desk_protocol::ModelRefreshDto::Manual,
                model_refresh,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort,
                    routing_tools: false,
                    auto_fallback,
                    af_coding_delegation: auto_fallback,
                    read_only: !id.eq_ignore_ascii_case("agy")
                        && !id.eq_ignore_ascii_case("antigravity"),
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            }
        };
        state.set_registry(ProviderRegistry::new(vec![
            make_desc(
                "claude",
                "Claude",
                &["claude-code"],
                desk_protocol::ModelRefreshDto::Background,
                true,
                true,
            ),
            make_desc(
                "codex",
                "Codex",
                &[],
                desk_protocol::ModelRefreshDto::Background,
                true,
                true,
            ),
            make_desc(
                "agy",
                "Antigravity",
                &["antigravity"],
                desk_protocol::ModelRefreshDto::Manual,
                false,
                false,
            ),
        ]));
        state.set_providers(vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "claude-opus-4-6".to_string(),
                    label: "Claude Opus 4.6".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("high".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                supports_effort: false,
                discovery_status: Some("pending".to_string()),
                discovery_error: None,
                models: Vec::new(),
            },
        ]);

        state.open_blank_form();
        state.set_subagent_mode(SubagentModeChoice::Manual);
        state.set_subagent_slot_harness(0, "agy");
        assert_eq!(
            state.pending_model_refresh_provider_id("agy").as_deref(),
            Some("agy")
        );
        assert_eq!(
            state
                .pending_model_refresh_provider_id("antigravity")
                .as_deref(),
            Some("agy")
        );
        assert_eq!(
            state.subagent_models_status_notice("agy", true).as_deref(),
            Some("모델 목록을 불러오는 중...")
        );
        assert!(
            state
                .effort_choices_for_subagent_slot("agy", None)
                .is_empty()
        );
        assert!(
            !state
                .effort_choices_for_subagent_slot("claude", Some("claude-opus-4-6"))
                .is_empty()
        );
        state.set_subagent_slot_effort(0, Some("high".to_string()));
        assert_eq!(state.subagent_slots[0].effort, None);
        let cfg = state.build_subagent_config();
        assert_eq!(cfg.sub_agents[0].effort, None);

        state.set_providers(vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "claude-opus-4-6".to_string(),
                    label: "Claude Opus 4.6".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("high".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                supports_effort: false,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![
                    PickerModelOption {
                        id: "gemini-4-neon-high".to_string(),
                        label: "Gemini 4 Neon (High)".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: Vec::new(),
                        default_effort: None,
                        is_default: true,
                    },
                    PickerModelOption {
                        id: "claude-opus-5-5-high".to_string(),
                        label: "Claude Opus 5.5 (High)".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: Vec::new(),
                        default_effort: None,
                        is_default: false,
                    },
                ],
            },
        ]);

        assert_eq!(state.pending_model_refresh_provider_id("agy"), None);
        assert_eq!(state.subagent_models_status_notice("agy", false), None);
        let agy_models = state.models_for_subagent_provider("agy");
        assert_eq!(agy_models.len(), 2);
        assert_eq!(agy_models[0].id, "gemini-4-neon-high");
        assert_eq!(state.models_for_subagent_provider("antigravity").len(), 2);
        assert!(
            state
                .effort_choices_for_subagent_slot("antigravity", Some("gemini-4-neon-high"))
                .is_empty()
        );
        state.set_subagent_slot_model(0, Some("gemini-4-neon-high".to_string()));
        state.set_subagent_slot_effort(0, Some("high".to_string()));
        assert_eq!(state.subagent_slots[0].effort, None);

        state.set_providers(vec![PickerProvider {
            id: "agy".to_string(),
            display_name: "Antigravity".to_string(),
            supports_effort: false,
            discovery_status: Some("failed".to_string()),
            discovery_error: Some("agy cli error".to_string()),
            models: Vec::new(),
        }]);
        assert_eq!(state.pending_model_refresh_provider_id("agy"), None);
        assert_eq!(
            state.subagent_models_status_notice("agy", false).as_deref(),
            Some("agy cli error")
        );

        assert_eq!(
            state.begin_subagent_model_refresh("agy", true).as_deref(),
            Some("agy")
        );
        assert!(state.is_subagent_provider_refreshing("agy"));
        assert_eq!(state.begin_subagent_model_refresh("agy", true), None);

        let unchanged_failed = state.providers.clone();
        assert!(state.set_providers(unchanged_failed));
        assert!(!state.is_subagent_provider_refreshing("agy"));

        assert_eq!(
            state.begin_subagent_model_refresh("agy", true).as_deref(),
            Some("agy")
        );
        assert!(state.set_providers(vec![PickerProvider {
            id: "claude".to_string(),
            display_name: "Claude".to_string(),
            supports_effort: true,
            discovery_status: Some("live".to_string()),
            discovery_error: None,
            models: Vec::new(),
        }]));
        assert!(!state.is_subagent_provider_refreshing("agy"));

        state.reset();
        assert!(state.refreshing_model_providers.is_empty());
        assert!(state.auto_refreshed_model_providers.is_empty());

        state.set_providers(vec![
            PickerProvider {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                supports_effort: true,
                discovery_status: Some("live".to_string()),
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "gpt-5.3".to_string(),
                    label: "GPT-5.3".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
            PickerProvider {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                supports_effort: false,
                discovery_status: Some("pending".to_string()),
                discovery_error: None,
                models: Vec::new(),
            },
        ]);
        let saved_cfg = BotSubagentConfig {
            mode: "manual".to_string(),
            max_concurrency: 2,
            failover_on_limit: true,
            sub_agents: vec![
                BotSubagentSpec {
                    harness: "codex".to_string(),
                    model: Some("gpt-5.4-unlisted".to_string()),
                    effort: Some("xhigh".to_string()),
                    ..Default::default()
                },
                BotSubagentSpec {
                    harness: "antigravity".to_string(),
                    model: Some("gemini-4-neon-high".to_string()),
                    effort: Some("high".to_string()),
                    ..Default::default()
                },
            ],
        };
        state.hydrate_subagent_config(Some(&saved_cfg));
        assert_eq!(state.subagent_slots[0].effort.as_deref(), Some("xhigh"));
        assert_eq!(state.subagent_slots[1].effort, None);
        let rebuilt = state.build_subagent_config();
        assert_eq!(rebuilt.sub_agents[0].effort.as_deref(), Some("xhigh"));
        assert_eq!(rebuilt.sub_agents[1].effort, None);
    }

    #[test]
    fn market_research_preset_and_template_populate_deep_research_fields_and_unique_aliases() {
        use std::collections::HashSet;

        let mut state = AddBotModalState::default();
        state.apply_preset(MARKET_RESEARCH_PRESET_INDEX);
        let preset_req = state.build_request().expect("market research preset");
        assert_eq!(preset_req.display_name, "시장조사");
        assert_eq!(preset_req.slug, MARKET_RESEARCH_SLUG);
        assert_eq!(
            preset_req.origin_template_id.as_deref(),
            Some(MARKET_RESEARCH_SLUG)
        );
        assert_eq!(preset_req.execution_mode.as_deref(), Some("single_pass"));
        assert!(is_valid_server_slug(&preset_req.slug));

        let instructions = preset_req
            .instructions_md
            .as_deref()
            .expect("market research default instructions");
        for required_phrase in [
            "desk/deep-research",
            "병렬",
            "1차 출처",
            "출처 URL",
            "경쟁 제품",
            "2문장",
            "Unresolved",
            "@딥드릴",
        ] {
            assert!(
                instructions.contains(required_phrase),
                "Market research instructions missing '{required_phrase}'"
            );
        }

        let mkt_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == MARKET_RESEARCH_SLUG)
            .expect("market-research template");
        assert_eq!(mkt_tpl.category, PickerCategory::PlanningDocs);
        assert_eq!(
            mkt_tpl.default_instructions,
            MARKET_RESEARCH_DEFAULT_INSTRUCTIONS
        );
        assert!(mkt_tpl.bundle_items.iter().any(|item| {
            item.detail == "deep-research" && item.status == BundleItemStatus::Included
        }));

        let mut alias_set = HashSet::new();
        for tpl in BOT_TEMPLATES {
            for alias in tpl.aliases {
                assert!(
                    alias_set.insert(*alias),
                    "duplicate template alias '{alias}' on {}",
                    tpl.id
                );
            }
        }

        state.set_existing_bots(vec![picker_bot(
            "b-mkt-1",
            MARKET_RESEARCH_SLUG,
            "시장조사",
            "active",
        )]);
        assert_eq!(
            state
                .matching_existing_bot(mkt_tpl)
                .map(|b| b.bot_id.as_str()),
            Some("b-mkt-1")
        );
        state.apply_template(mkt_tpl);
        let second_req = state.build_request().expect("second market research bot");
        assert_eq!(second_req.display_name, "시장조사 2");
        assert_eq!(second_req.slug, "market-research-2");
        assert_eq!(
            second_req.instructions_md.as_deref(),
            Some(MARKET_RESEARCH_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(PRESET_NEW_BIZ_MEMBERS[0].slug_base, MARKET_RESEARCH_SLUG);
        assert_eq!(
            PRESET_NEW_BIZ_MEMBERS[0].instructions,
            MARKET_RESEARCH_DEFAULT_INSTRUCTIONS
        );
    }

    #[test]
    fn resolve_latest_template_instructions_matches_origin_slug_room_and_display_name() {
        assert_eq!(
            resolve_latest_template_instructions("custom-slug", Some("pr_review"), "커스텀"),
            Some(PR_REVIEW_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions(
                "custom-slug",
                Some("coding_coordinator"),
                "커스텀"
            ),
            Some(PR_REVIEW_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("custom-slug", Some("coding-lead"), "커스텀"),
            Some(CODING_LEAD_DEFAULT_INSTRUCTIONS)
        );

        assert_eq!(
            resolve_latest_template_instructions("coding-lead-2", None, "내 봇"),
            Some(CODING_LEAD_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("pr_review_3", None, "내 봇"),
            Some(PR_REVIEW_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("daily-watch-competitors", None, "감시"),
            Some(COMPETITOR_REPO_WATCH_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("daily-watch-competitors-2", None, "감시"),
            Some(COMPETITOR_REPO_WATCH_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("redteam-verifier-4", None, "커스텀"),
            Some(ROOM_REDTEAM_VERIFIER_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("ui-design-bot-2", None, "커스텀"),
            Some(UI_DESIGN_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("qa-verifier", None, "커스텀"),
            Some(QA_VERIFIER_DEFAULT_INSTRUCTIONS)
        );

        assert_eq!(
            resolve_latest_template_instructions("unknown-slug", None, "  경쟁 레포 일일 감시 2 "),
            Some(COMPETITOR_REPO_WATCH_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("unknown-slug", None, "신기능 리서처 봇"),
            Some(RESEARCH_BRIEF_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("unknown-slug", None, "에이전트플로우 개선 설계"),
            Some(DECISION_BRIEF_GRILL_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("unknown-slug", None, "시장조사 봇 2"),
            Some(MARKET_RESEARCH_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("unknown-slug", None, "완전 커스텀 개인 비서"),
            None
        );

        for starter in &ROOM_PRESET_STARTERS {
            for bot in starter.helper_bots.iter().chain(starter.member_bots.iter()) {
                assert_eq!(
                    resolve_latest_template_instructions(bot.slug_base, None, ""),
                    Some(bot.instructions),
                    "room preset bot {} must resolve by slug_base",
                    bot.slug_base
                );
                assert!(
                    resolve_latest_template_instructions("unmatched-slug", None, bot.display_name)
                        .is_some(),
                    "room preset bot {} must resolve by display_name",
                    bot.display_name
                );
            }
        }
    }

    #[test]
    fn is_legacy_or_empty_bot_instructions_detects_empty_and_pre_deep_drill_defaults() {
        assert!(is_legacy_or_empty_bot_instructions(None));
        assert!(is_legacy_or_empty_bot_instructions(Some("")));
        assert!(is_legacy_or_empty_bot_instructions(Some("   \n\t  ")));
        assert!(is_legacy_or_empty_bot_instructions(Some(
            "칭찬 금지. 출처 없는 주장은 전부 표시하고 가장 약한 가정 3가지만 공격적으로 반박한 뒤 통과·보류·기각을 판정합니다."
        )));
        assert!(is_legacy_or_empty_bot_instructions(Some(
            "  시장 규모, 경쟁사, 수치 근거를 출처 URL과 함께 구조화된 보고서로 정리합니다.  "
        )));
        assert!(is_legacy_or_empty_bot_instructions(Some(
            "검증을 통과한 핵심 가치 1~2개만 반영해 DESIGN.md 토큰과 데스크톱·모바일 HTML/SVG 인터랙티브 목업을 생성합니다."
        )));
        assert!(is_legacy_or_empty_bot_instructions(Some(
            "AgentFlow의 UI 디자인 전담 전문가로서, 픽셀이나 코드를 배치하기 전에 아래 설계 워크플로를 반드시 순서대로 따르세요."
        )));
        assert!(is_legacy_or_empty_bot_instructions(Some(
            "시니어 프로덕트·UI 디자인 전문가로서, 픽셀이나 코드를 배치하기 전에 아래 설계 워크플로를 반드시 순서대로 따르세요.\n5. brief-preview.html"
        )));
        assert!(!is_legacy_or_empty_bot_instructions(Some(
            UI_DESIGN_DEFAULT_INSTRUCTIONS
        )));
        assert!(!is_legacy_or_empty_bot_instructions(Some(
            "우리 팀 전용 커스텀 프롬프트입니다. 절대 자동으로 덮어쓰지 마세요."
        )));
        assert!(!is_legacy_or_empty_bot_instructions(Some(
            ROOM_REDTEAM_VERIFIER_INSTRUCTIONS
        )));
        let legacy_usability_critic = concat!(
            "시니어 접근성·UX 비평가 기준으로 감상평 대신 측정 가능한 시각·조작·반응형 결함만 구체적으로 지적하세요.\n\n",
            "1. 전문가 핵심 관점: 첫 화면 3초 내 핵심 행동 인지 여부, 정보 위계 혼잡, 다크/라이트 대비 깨짐, 좁은 모바일 폭 오버플로·잘림, 키보드·포커스 트랩을 우선 감사합니다.\n",
            "2. 원시 1차 자료: 설명 문구 대신 실제 생성된 HTML/CSS/SVG 코드, 색상 토큰 값, 레이아웃 치수, 렌더링 캡처에서 출발합니다.\n",
            "3. 방법·도구: WCAG 2.2 AA 대비(일반 4.5:1, 대형·UI 3:1), 44px(모바일 48dp) 터치 타깃, 360px/768px/1280px 뷰포트 깨짐을 수치로 점검하고 `@UI 디자인 봇`에게 수정 항목만 넘깁니다.\n",
            "4. 객관적 검증 기준: 모든 지적에 정확한 요소·수치(예: 대비비, px 크기, 오버플로 폭)와 통과 기준을 명시합니다."
        );
        assert!(is_legacy_or_empty_bot_instructions(Some(
            legacy_usability_critic
        )));
        assert!(!is_legacy_or_empty_bot_instructions(Some(
            ROOM_USABILITY_A11Y_CRITIC_INSTRUCTIONS
        )));
        assert_eq!(
            resolve_latest_template_instructions(
                "usability-a11y-critic",
                None,
                "사용성·접근성 비평 봇",
            ),
            Some(ROOM_USABILITY_A11Y_CRITIC_INSTRUCTIONS)
        );
        let ui_preset = &BOT_QUICK_PRESETS[UI_DESIGN_PRESET_INDEX];
        assert!(!ui_preset.role.contains('`'));
        assert!(!ui_preset.role.contains("desk/multi-platform-ui-design"));
        let ui_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == UI_DESIGN_SLUG)
            .expect("ui-design template");
        for label in [ui_tpl.role, ui_tpl.summary, ui_tpl.sample_message] {
            assert!(
                !label.contains('`'),
                "plain-text UI label must not contain backticks: {label}"
            );
            assert!(
                !label.contains("desk/multi-platform-ui-design"),
                "plain-text UI label must not expose internal skill path: {label}"
            );
        }
    }

    #[test]
    fn edit_instructions_state_applies_latest_template_prompt_when_outdated() {
        let mut state = AddBotModalState {
            mode: AddBotModalMode::EditInstructions,
            editing_bot_id: Some("bot-redteam".to_string()),
            ..Default::default()
        };
        state.set_editing_bot_identity(
            Some("redteam-verifier-2".to_string()),
            None,
            Some("레드팀 검증 봇"),
        );
        state.instructions_composer.replace_text_in_range(
            None,
            "칭찬 금지. 출처 없는 주장은 전부 표시하고 가장 약한 가정 3가지만 공격적으로 반박한 뒤 통과·보류·기각을 판정합니다.",
        );

        assert_eq!(
            state.pending_latest_template_instructions(),
            Some(ROOM_REDTEAM_VERIFIER_INSTRUCTIONS)
        );
        assert!(state.apply_latest_template_instructions());
        assert_eq!(
            state.instructions_composer.text(),
            ROOM_REDTEAM_VERIFIER_INSTRUCTIONS
        );
        assert_eq!(state.pending_latest_template_instructions(), None);
        assert!(!state.apply_latest_template_instructions());
    }

    #[test]
    fn ui_design_and_coding_presets_default_to_workspace_write_mode() {
        let mut ui_state = AddBotModalState::default();
        ui_state.apply_preset(UI_DESIGN_PRESET_INDEX);
        assert_eq!(ui_state.write_mode, BotWriteModeChoice::WorkspaceWrite);
        let ui_req = ui_state.build_request().expect("ui design req");
        assert_eq!(ui_req.write_mode.as_deref(), Some("workspace_write"));

        let mut coding_state = AddBotModalState::default();
        coding_state.apply_preset(1);
        assert_eq!(coding_state.write_mode, BotWriteModeChoice::WorkspaceWrite);
        let coding_req = coding_state.build_request().expect("coding req");
        assert_eq!(coding_req.write_mode.as_deref(), Some("workspace_write"));

        let mut research_state = AddBotModalState::default();
        research_state.apply_preset(MARKET_RESEARCH_PRESET_INDEX);
        assert_eq!(research_state.write_mode, BotWriteModeChoice::ReadOnly);
        let research_req = research_state.build_request().expect("research req");
        assert_eq!(research_req.write_mode.as_deref(), Some("read_only"));

        assert_eq!(
            BotWriteModeChoice::default_for_preset_id("ui-design"),
            BotWriteModeChoice::WorkspaceWrite
        );
        assert_eq!(
            BotWriteModeChoice::default_for_preset_id("coding-lead"),
            BotWriteModeChoice::WorkspaceWrite
        );
        assert_eq!(
            BotWriteModeChoice::default_for_preset_id("coding"),
            BotWriteModeChoice::WorkspaceWrite
        );
        assert_eq!(
            BotWriteModeChoice::default_for_preset_id("custom-bot"),
            BotWriteModeChoice::ReadOnly
        );

        let mut tpl_state = AddBotModalState::default();
        let ui_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == UI_DESIGN_SLUG)
            .expect("ui-design template");
        tpl_state.apply_template(ui_tpl);
        assert!(tpl_state.lock_safe_tier);
        assert_eq!(tpl_state.write_mode, BotWriteModeChoice::ReadOnly);
        tpl_state.write_mode = BotWriteModeChoice::WorkspaceWrite;
        let locked_tpl_req = tpl_state.build_request().expect("locked template req");
        assert_eq!(locked_tpl_req.write_mode.as_deref(), Some("read_only"));

        let mut link_state = AddBotModalState::default();
        link_state
            .link_url_composer
            .replace_text_in_range(None, "https://example.com/coding-bot.json");
        link_state.apply_link_url().expect("link import");
        assert_eq!(link_state.mode, AddBotModalMode::ImportPack);
        assert_eq!(link_state.active_tab, AddBotTab::Import);
        assert_eq!(link_state.import_state.import_mode, ImportInputMode::Link);
        assert_eq!(
            link_state.import_state.url_composer.text(),
            "https://example.com/coding-bot.json"
        );
        assert!(link_state.name_composer.text().is_empty());
        assert!(link_state.role_composer.text().is_empty());
        assert!(link_state.lock_safe_tier);
        assert_eq!(link_state.write_mode, BotWriteModeChoice::ReadOnly);
    }

    #[test]
    fn codebase_gardener_preset_and_template_enforce_ssot_and_safe_defaults() {
        let preset = &BOT_QUICK_PRESETS[CODEBASE_GARDENER_PRESET_INDEX];
        assert_eq!(preset.slug_base, CODEBASE_GARDENER_SLUG);
        assert_eq!(preset.display_name, "코드 정원사");
        assert_eq!(preset.execution_mode, "single_pass");
        assert!(!preset.role.contains('`'));
        assert!(!preset.role.contains("desk/codebase-gardener"));

        let mut state = AddBotModalState::default();
        state.apply_preset(CODEBASE_GARDENER_PRESET_INDEX);
        assert_eq!(state.write_mode, BotWriteModeChoice::ReadOnly);
        let preset_req = state.build_request().expect("gardener preset request");
        assert_eq!(preset_req.slug, CODEBASE_GARDENER_SLUG);
        assert_eq!(preset_req.display_name, "코드 정원사");
        assert_eq!(
            preset_req.origin_template_id.as_deref(),
            Some(CODEBASE_GARDENER_SLUG)
        );
        assert_eq!(preset_req.execution_mode.as_deref(), Some("single_pass"));
        assert_eq!(preset_req.autonomy_level, 0);
        assert_eq!(preset_req.write_mode.as_deref(), Some("read_only"));
        assert!(is_valid_server_slug(&preset_req.slug));

        let instructions = preset_req
            .instructions_md
            .as_deref()
            .expect("gardener default instructions");
        assert!(
            instructions.len() < 1_500,
            "default instructions should stay concise and delegate to SSOT skill, got {} bytes",
            instructions.len()
        );
        for required_phrase in [
            "desk/codebase-gardener",
            "references/report-template.md",
            "최대 3건",
            "Markdown",
            "Mermaid",
            "HTML",
            "delegate-af",
        ] {
            assert!(
                instructions.contains(required_phrase),
                "gardener instructions missing '{required_phrase}'"
            );
        }

        let tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == CODEBASE_GARDENER_SLUG)
            .expect("codebase-gardener template");
        assert_eq!(tpl.category, PickerCategory::Coding);
        assert!(!tpl.needs_setup);
        assert!(tpl.bundle_items.iter().any(|item| {
            item.detail == "codebase-gardener" && item.status == BundleItemStatus::Included
        }));
        assert!(tpl.bundle_items.iter().any(|item| {
            item.status == BundleItemStatus::StartsOff && item.title.contains("주간")
        }));
        for label in [tpl.role, tpl.summary, tpl.sample_message, tpl.sample_note] {
            assert!(
                !label.contains('`'),
                "plain-text UI label must not contain backticks: {label}"
            );
            assert!(
                !label.contains("desk/codebase-gardener"),
                "plain-text UI label must not expose internal skill path: {label}"
            );
        }

        let mut tpl_state = AddBotModalState::default();
        tpl_state.apply_template(tpl);
        assert!(tpl_state.lock_safe_tier);
        assert!(
            tpl_state
                .selected_template_badge_chips
                .iter()
                .any(|(label, _)| label.contains("자동화 1개 · 꺼진 채로"))
        );
        tpl_state.approval_tier = ApprovalTier::AskDangerousOnly;
        tpl_state.write_mode = BotWriteModeChoice::WorkspaceWrite;
        let locked_req = tpl_state.build_request().expect("locked gardener template");
        assert_eq!(locked_req.autonomy_level, 0);
        assert_eq!(locked_req.write_mode.as_deref(), Some("read_only"));
        assert_eq!(locked_req.execution_mode.as_deref(), Some("single_pass"));

        state.set_existing_bots(vec![picker_bot(
            "b-gardener-1",
            "codebase-gardener",
            "코드 정원사",
            "active",
        )]);
        state.apply_preset(CODEBASE_GARDENER_PRESET_INDEX);
        let second_req = state.build_request().expect("second gardener preset");
        assert_eq!(second_req.slug, "codebase-gardener-2");
        assert_eq!(second_req.display_name, "코드 정원사 2");

        assert_eq!(
            resolve_latest_template_instructions("codebase-gardener-2", None, "커스텀"),
            Some(CODEBASE_GARDENER_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions(
                "custom-slug",
                Some("codebase_gardener"),
                "커스텀"
            ),
            Some(CODEBASE_GARDENER_DEFAULT_INSTRUCTIONS)
        );
        assert_eq!(
            resolve_latest_template_instructions("custom-slug", None, "코드 정원사"),
            Some(CODEBASE_GARDENER_DEFAULT_INSTRUCTIONS)
        );
    }

    #[test]
    fn g42_and_g68_create_request_forwards_selected_account_filtered_by_harness_and_exec_host() {
        let mut state = AddBotModalState::default();
        let make_desc = |id: &str, display_name: &str, auto_fallback: bool| {
            desk_protocol::ProviderDescriptorDto {
                id: id.to_string(),
                display_name: display_name.to_string(),
                aliases: Vec::new(),
                enabled: true,
                setup_label: display_name.to_string(),
                setup_subtitle: String::new(),
                login_command: None,
                login_deferred_to_session: false,
                manual_refresh_only: false,
                model_refresh: desk_protocol::ModelRefreshDto::Background,
                capabilities: desk_protocol::ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback,
                    af_coding_delegation: auto_fallback,
                    read_only: true,
                    ..Default::default()
                },
                cli_sync_supported: false,
                cli_sync_path: None,
                config_root: None,
                ..Default::default()
            }
        };
        state.set_registry(ProviderRegistry::new(vec![
            make_desc("claude", "Claude", true),
            make_desc("codex", "Codex", true),
        ]));
        state.sync_accounts(vec![
            sample_provider_account("acct-codex-1", "codex", "Codex One", true),
            sample_provider_account("acct-claude-1", "claude", "Claude One", true),
        ]);
        state.open_blank_form();
        state
            .name_composer
            .replace_text_in_range(None, "계정 지정 봇");
        state.selected_agent_harness = "claude".to_string();
        state.cycle_account();
        assert_eq!(state.selected_account_id.as_deref(), Some("acct-claude-1"));
        state.cycle_account();
        assert_eq!(state.selected_account_id, None);
        state.cycle_account();
        assert_eq!(state.selected_account_id.as_deref(), Some("acct-claude-1"));

        state.selected_host_id = "local".to_string();
        state.selected_avatar_preset = 5;
        let req = state.build_request().expect("build request");
        assert_eq!(req.agent_harness.as_deref(), Some("claude"));
        assert_eq!(req.account_id.as_deref(), Some("acct-claude-1"));
        assert_eq!(req.exec_host_id.as_deref(), Some("local"));
        assert_eq!(req.avatar_seed.as_deref(), Some("preset:5"));
        let json = serde_json::to_value(&req).expect("serialize");
        assert_eq!(json["accountId"], "acct-claude-1");
        assert_eq!(json["execHostId"], "local");
        assert_eq!(json["avatarSeed"], "preset:5");
    }

    #[test]
    fn create_options_populates_hosts_and_enforces_selectable_selection() {
        let options: BotCreateOptionsResponse = serde_json::from_value(serde_json::json!({
            "kinds": ["primary", "specialist", "ephemeral"],
            "autonomyLevels": [0, 1, 2, 3],
            "hosts": [
                {
                    "hostId": "local",
                    "kind": "local",
                    "label": "로컬 Mac (macOS)",
                    "address": "127.0.0.1",
                    "state": "ready",
                    "selectable": true
                },
                {
                    "hostId": "mini-office",
                    "kind": "ssh",
                    "label": "사무실 Mac mini",
                    "address": "100.64.0.9",
                    "state": "server_required",
                    "selectable": false
                },
                {
                    "hostId": "lab-linux",
                    "kind": "remote_agentflow",
                    "label": "연구실 서버",
                    "address": "100.64.0.12",
                    "state": "ready",
                    "selectable": true
                }
            ],
            "importCandidates": [
                {
                    "sourceId": "local_markdown",
                    "label": "로컬 마크다운 봇",
                    "detected": true
                }
            ]
        }))
        .expect("deserialize create-options");

        let mut state = AddBotModalState::default();
        state.selected_host_id = "mini-office".to_string();
        state.resolve_host_id = Some("mini-office".to_string());
        state.begin_create_options_load(2, Some(7));
        state.open_blank_form();
        state
            .name_composer
            .replace_text_in_range(None, "대기 중 봇");
        assert!(state.build_request().is_err());
        assert!(!state.apply_create_options_result_for(
            1,
            7,
            Ok(BotCreateOptionsResponse::default())
        ));
        assert!(!state.apply_create_options_result_for(
            2,
            6,
            Ok(BotCreateOptionsResponse::default())
        ));
        assert!(state.apply_create_options_result_for(2, 7, Ok(options)));
        assert_eq!(state.hosts.len(), 3);
        assert!(state.hosts_loaded);
        assert!(state.hosts_error.is_none());
        assert_eq!(state.selected_host_id, "local");
        assert_eq!(state.resolve_host_id.as_deref(), Some("mini-office"));
        assert!(!state.hosts[1].available);
        assert!(state.hosts[1].blocked_reason.is_some());
        assert!(state.hosts[1].resolve_hint.is_some());
        assert!(state.hosts[2].available);

        state.open_blank_form();
        state.name_composer.replace_text_in_range(None, "원격 봇");
        state.selected_host_id = "mini-office".to_string();
        assert!(state.build_request().is_err());

        state.selected_host_id = "lab-linux".to_string();
        let req = state
            .build_request()
            .expect("build request with selectable remote host");
        assert_eq!(req.exec_host_id.as_deref(), Some("lab-linux"));

        state.begin_create_options_load(3, Some(7));
        assert!(state.apply_create_options_result_for(3, 7, Err("offline".to_string())));
        assert!(state.hosts.is_empty());
        assert!(!state.hosts_loaded);
        assert_eq!(state.hosts_error.as_deref(), Some("offline"));
        assert!(state.build_request().is_err());

        state.set_create_options(&BotCreateOptionsResponse::default());
        assert_eq!(state.hosts.len(), 1);
        assert_eq!(state.hosts[0].host_id, "local");
        assert_eq!(state.selected_host_id, "local");
        assert!(state.hosts_error.is_none());
    }
}
