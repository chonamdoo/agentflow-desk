use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    BotCapabilityInput, CreateBotRequest, CreateRoomRequest, ProviderAccountWithStatus, RoomMode,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::bot_avatars::{
    ResolvedBotAvatar, import_custom_avatar_file, render_custom_avatar_image,
    render_resolved_bot_avatar, resolve_bot_avatar,
};
use crate::bot_import_views::{
    AddBotImportHandlers, AddBotTab, GalleryImportState, ImportInputMode, render_gallery_tab,
    render_import_tab,
};
use crate::composer::{
    ComposerBuffer, CursorBlink, build_composer_text_runs, clamp_composer_scroll,
    compute_wrapped_caret, paint_wrapped_selection,
};
use crate::icons::{IconName, bot_character_avatar, icon_svg};
use crate::selectable_text::selection_highlight_color;
use crate::theme::{
    StatusTone, ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius, space,
    type_scale,
};

use crate::ui_components::{BotExecutionMode, DEEP_DRILL_SLUG, render_bot_execution_selector};

actions!(desk_add_bot, [AddBotPaste]);

pub const DEEP_DRILL_DEFAULT_INSTRUCTIONS: &str = "주제와 무관하게 깊은 탐구와 자동 실행을 수행할 때 아래 4단계 분석 후 프롬프트를 재작성해 즉시 실행하세요.\n\nI want a deeper version of this task, not a bigger one. Before rewriting it: (1) say what a top professional in this field would do here that I'm not asking for; (2) name the rawest material they would start from instead of what has already been digested for me; (3) name the specific methods and tools they would use; (4) say what, other than you or me, would show the result is right. Then rewrite my prompt to ask for exactly that.\n\n반드시 <rewritten_prompt>...</rewritten_prompt> 태그 안에 실행 가능한 최종 프롬프트를 작성하세요.";

const DEEP_DRILL_MENTION_HINT: &str =
    "세션 대화에서 @deep-drill 로 맥락을 넘겨 심화 실행할 수 있습니다.";

const DEEP_DRILL_PRESET: BotQuickPreset = BotQuickPreset {
    slug_base: DEEP_DRILL_SLUG,
    display_name: "딥 드릴",
    role: "4가지 전문가 분석 프레임으로 프롬프트를 심화·재작성하고 자동 실행까지 완수합니다.",
    default_instructions: DEEP_DRILL_DEFAULT_INSTRUCTIONS,
    execution_mode: BotExecutionMode::RewriteAndExecute.as_str(),
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotQuickPreset {
    pub slug_base: &'static str,
    pub display_name: &'static str,
    pub role: &'static str,
    pub default_instructions: &'static str,
    pub execution_mode: &'static str,
}

pub const BOT_QUICK_PRESETS: [BotQuickPreset; 8] = [
    DEEP_DRILL_PRESET,
    BotQuickPreset {
        slug_base: "coding-lead",
        display_name: "코딩",
        role: "등록된 저장소를 점검하고 수정 계획과 작업 맡기기를 돕습니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "research-brief",
        display_name: "리서치 브리프 봇",
        role: "주제별 자료를 조사하고 출처가 분명한 핵심 브리프를 정리합니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "email-inbox",
        display_name: "이메일·인박스 봇",
        role: "받은 메일과 메시지를 분류하고 답장 초안을 준비합니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "incident-ops",
        display_name: "장애 대응 봇",
        role: "로그와 알림을 요약해 장애 원인과 즉시 대응 체크리스트를 정리합니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "content-studio",
        display_name: "콘텐츠 스튜디오 봇",
        role: "문서·공지·릴리즈 노트 초안을 일관된 어조로 작성하고 다듬습니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "data-audit",
        display_name: "데이터 정합 봇",
        role: "표·지표·데이터 정합성을 점검하고 이상 항목을 보고합니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
    BotQuickPreset {
        slug_base: "routine-doctor",
        display_name: "자동 점검 봇",
        role: "모델 호출 없이 주기 점검과 상태 확인을 수행합니다.",
        default_instructions: "",
        execution_mode: BotExecutionMode::SinglePass.as_str(),
    },
];

pub const DEFAULT_BOT_ROLE: &str = "사용자의 요청을 정리하고 안전하게 처리하는 업무 도우미입니다.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddBotModalMode {
    #[default]
    Picker,
    CreateForm,
    EditInstructions,
    ImportPack,
    CreateRoom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoomPresetStarter {
    pub title: &'static str,
    pub mode: RoomMode,
    pub description: &'static str,
    pub starter: &'static str,
}

pub const ROOM_PRESET_STARTERS: [RoomPresetStarter; 3] = [
    RoomPresetStarter {
        title: "버그 조사 → 코딩 → 릴리스",
        mode: RoomMode::Pipeline,
        description: "원인 파악부터 수정·QA 검증까지 봇이 순서대로 이어받습니다.",
        starter: "원인을 조사한 뒤 수정 방향과 릴리스 전 확인 사항을 순서대로 정리해 주세요.",
    },
    RoomPresetStarter {
        title: "주간 리뷰",
        mode: RoomMode::Standup,
        description: "참여한 모든 봇이 한 번씩 진행 현황과 막힌 점을 보고합니다.",
        starter: "이번 주 진행한 작업, 막힌 점, 다음 주 우선순위를 각자 한 번씩 공유해 주세요.",
    },
    RoomPresetStarter {
        title: "모바일 QA · 수정 연계",
        mode: RoomMode::Pipeline,
        description: "모바일 QA 결과를 바탕으로 원인 분석과 재검증 순서를 이어갑니다.",
        starter: "모바일 QA 결과를 확인하고 필요한 수정과 재실행 순서를 이어서 정리해 주세요.",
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
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PickerCategory {
    MyBots,
    #[default]
    All,
    Coding,
    ReleasesCi,
    SupportTriage,
    PlanningDocs,
    Ops,
    Personal,
}

impl PickerCategory {
    pub const ALL: [Self; 8] = [
        Self::MyBots,
        Self::All,
        Self::Coding,
        Self::ReleasesCi,
        Self::SupportTriage,
        Self::PlanningDocs,
        Self::Ops,
        Self::Personal,
    ];

    pub const TEMPLATE_GROUPS: [Self; 6] = [
        Self::Coding,
        Self::ReleasesCi,
        Self::SupportTriage,
        Self::PlanningDocs,
        Self::Ops,
        Self::Personal,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::MyBots => "내 봇",
            Self::All => "모두",
            Self::Coding => "코딩",
            Self::ReleasesCi => "릴리스·CI",
            Self::SupportTriage => "분류·지원",
            Self::PlanningDocs => "기획·문서",
            Self::Ops => "운영",
            Self::Personal => "개인",
        }
    }

    /// Returns category-specific role guidance copy when a category needs explicit framing.
    pub fn role_hint(self) -> Option<PickerRoleHint> {
        match self {
            Self::Coding => Some(PickerRoleHint {
                primary: "기능 구현·코드 수정은 프로젝트 대화에서 바로 진행합니다. 여기서는 여러 저장소에 재사용할 리뷰·점검 봇을 고릅니다.",
                secondary: "여러 저장소 조사, 그룹 대화·외부 채널 연계, 고정 모델·스킬 프리셋으로 승인 후 코딩 위임이 필요하면 큐레이션 팩의 코딩 봇을 사용하세요.",
                curated_cta: "큐레이션 팩에서 코딩 봇 보기",
            }),
            _ => None,
        }
    }
}

/// Role guidance copy and curated-pack CTA displayed for a picker category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PickerRoleHint {
    pub primary: &'static str,
    pub secondary: &'static str,
    pub curated_cta: &'static str,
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
        match level {
            0 => Self::AskEveryTime,
            1 => Self::DraftOnly,
            2 => Self::AllowListed,
            _ => Self::AskDangerousOnly,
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
            return format!("쉬는 중 · {}", msg.timestamp_label);
        }
        "쉬는 중".to_string()
    }

    pub fn status_tone(&self) -> StatusTone {
        let lower = self.state.trim().to_ascii_lowercase();
        if lower == "paused" {
            return StatusTone::Refusal;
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
        StatusTone::Idle
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleItemStatus {
    Included,
    StartsOff,
    NotConnected,
}

impl BundleItemStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Included => "포함",
            Self::StartsOff => "꺼진 채로",
            Self::NotConnected => "연결 안 됨",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateBundleItem {
    pub title: &'static str,
    pub detail: &'static str,
    pub status: BundleItemStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotTemplateItem {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub category: PickerCategory,
    pub title: &'static str,
    pub role: &'static str,
    pub summary: &'static str,
    pub sample_message: &'static str,
    pub sample_note: &'static str,
    pub needs_setup: bool,
    pub bundle_items: &'static [TemplateBundleItem],
}

pub const BOT_TEMPLATES: [BotTemplateItem; 18] = [
    BotTemplateItem {
        id: "pr_review",
        aliases: &["coding_coordinator", "pr-review"],
        category: PickerCategory::Coding,
        title: "PR 리뷰",
        role: "고른 저장소에서 내 리뷰를 기다리는 PR을 하나씩 살펴보고 변경 요약과 체크포인트를 정리합니다.",
        summary: "고른 저장소에서 내 리뷰를 기다리는 PR을 하나씩 봅니다. 결과는 이 대화에 적고, 리뷰를 요청받을 때만 움직입니다.",
        sample_message: "#4121 재시도 횟수가 초기화되지 않아 다섯 번째 요청이 건너뛰어집니다. attempt를 finally에서 0으로 돌려야 합니다.",
        sample_note: "테스트는 통과했지만 이 경로를 덮는 테스트가 없습니다. 추가를 권합니다.",
        needs_setup: true,
        bundle_items: &[
            TemplateBundleItem {
                title: "PR 리뷰 체크리스트",
                detail: "pr-review-checklist",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "리뷰를 요청받을 때",
                detail: "첫 대화에서 시작",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "매일 09:00 미리 훑기",
                detail: "",
                status: BundleItemStatus::StartsOff,
            },
            TemplateBundleItem {
                title: "GitHub",
                detail: "",
                status: BundleItemStatus::NotConnected,
            },
        ],
    },
    BotTemplateItem {
        id: "bug_investigation",
        aliases: &["bug-reproduction"],
        category: PickerCategory::Coding,
        title: "버그 조사",
        role: "오류 로그와 재현 조건을 짚어 원인과 관련 테스트 지점을 정리합니다.",
        summary: "재현 절차와 스택 트레이스를 따라 원인이 되는 분기와 누락된 테스트를 좁혀 줍니다.",
        sample_message: "결제 취소 직후 재요청 시 409 상태가 반환되는 조건을 재현했습니다. 상태 전이 가드 2곳을 확인해 주세요.",
        sample_note: "직접 코드를 수정하기 전에 항상 확인을 요청합니다.",
        needs_setup: false,
        bundle_items: &[
            TemplateBundleItem {
                title: "버그 재현·원인 추적",
                detail: "bug-reproduction",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "질문할 때만 시작",
                detail: "첫 대화에서 시작",
                status: BundleItemStatus::Included,
            },
        ],
    },
    BotTemplateItem {
        id: "dependency_upgrade",
        aliases: &["dependency-upgrade"],
        category: PickerCategory::Coding,
        title: "의존성 올리기",
        role: "패키지 버전 업데이트와 호환성 변경 사항을 확인하고 영향 범위를 정리합니다.",
        summary: "주간 패키지 보안 권고와 메이저 변경 노트를 모아 안전하게 올릴 순서를 제안합니다.",
        sample_message: "이번 주 보안 패치 대상 패키지 2건을 찾았습니다. 깨지는 API 변경은 없고 lockfile 갱신만 필요합니다.",
        sample_note: "외부 PR 생성과 설치 명령은 확인 후에만 진행합니다.",
        needs_setup: false,
        bundle_items: &[
            TemplateBundleItem {
                title: "의존성 업데이트 점검",
                detail: "dependency-upgrade",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "매주 월 09:00 점검",
                detail: "",
                status: BundleItemStatus::StartsOff,
            },
        ],
    },
    BotTemplateItem {
        id: "security_audit",
        aliases: &["security-checklist", "tinkerbot"],
        category: PickerCategory::Coding,
        title: "보안 점검",
        role: "권한 경계, 입력 검증, 비밀 노출 위험을 읽기 전용으로 점검합니다.",
        summary: "새 라우트와 외부 입력 경계를 훑어 누락된 인증·경로 검증 항목을 보고합니다.",
        sample_message: "신규 업로드 경로에서 확장자 검사는 있으나 최대 본문 크기 제한이 빠져 있습니다.",
        sample_note: "읽기 전용 점검 결과와 재현 근거만 제공합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "보안 경계 점검",
            detail: "security-checklist",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "workspace_hygiene",
        aliases: &["workspace-hygiene"],
        category: PickerCategory::Coding,
        title: "워크스페이스 정리",
        role: "오래된 브랜치, 미사용 작업 디렉터리, 남은 임시 파일을 정리 목록으로 추립니다.",
        summary: "지울 파일과 남길 파일을 구분해 보여 주고, 실제 삭제 전에는 반드시 확인받습니다.",
        sample_message: "병합이 끝난 작업 트리 3곳을 찾았습니다. 삭제 전 변경 유무와 마지막 커밋을 정리했습니다.",
        sample_note: "파일·브랜치 삭제는 승인 없이 실행하지 않습니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "워크스페이스 정리 점검",
            detail: "workspace-hygiene",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "release_readiness",
        aliases: &["release-readiness"],
        category: PickerCategory::ReleasesCi,
        title: "릴리스 준비 상태",
        role: "체크리스트, 테스트 통과 여부, 남은 차단 이슈를 릴리스 전에 한 번에 점검합니다.",
        summary: "배포 전 체크 항목을 모아 아직 닫히지 않은 확인 사항만 추려 보여 줍니다.",
        sample_message: "v2.4 배포 전 확인 5개 중 4개는 통과했고, iOS 빌드 서명 확인 1건이 남아 있습니다.",
        sample_note: "배포 태그 생성과 릴리스 발행은 승인 후 진행합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "릴리스 준비 점검",
            detail: "release-readiness",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "release_notes",
        aliases: &["content_studio", "release-notes-style"],
        category: PickerCategory::ReleasesCi,
        title: "릴리스 노트",
        role: "커밋과 머지된 PR을 사용자 기준 변경 사항으로 묶어 릴리스 노트 초안을 작성합니다.",
        summary: "내부 구현 용어를 빼고 사용자에게 달라지는 점 중심으로 변경 노트를 정리합니다.",
        sample_message: "이번 릴리스 초안 3개 섹션을 작성했습니다. 두 번째 항목은 수치 근거 확인이 필요해 비워 두었습니다.",
        sample_note: "공지 발행은 항상 사람 확인 뒤에만 진행합니다.",
        needs_setup: false,
        bundle_items: &[
            TemplateBundleItem {
                title: "릴리스 노트 작성",
                detail: "release-notes-style",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "매주 금 17:00 초안 준비",
                detail: "",
                status: BundleItemStatus::StartsOff,
            },
        ],
    },
    BotTemplateItem {
        id: "ci_failure_triage",
        aliases: &["ci-failure-triage"],
        category: PickerCategory::ReleasesCi,
        title: "CI 실패 추적",
        role: "실패한 워크플로 로그에서 원인 구간과 반복 실패 여부를 요약합니다.",
        summary: "긴 CI 로그를 끝까지 읽지 않아도 실패한 테스트와 환경 원인을 첫 줄에 요약합니다.",
        sample_message: "macOS 검증 작업이 lint 단계에서 멈췄습니다. 2개 파일의 미사용 import 때문이며 재실행으로 풀리지 않습니다.",
        sample_note: "저장소 연동 후 실패 알림에 응답합니다.",
        needs_setup: true,
        bundle_items: &[
            TemplateBundleItem {
                title: "CI 실패 분류",
                detail: "ci-failure-triage",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "GitHub Actions",
                detail: "",
                status: BundleItemStatus::NotConnected,
            },
        ],
    },
    BotTemplateItem {
        id: "issue_triage",
        aliases: &["issue-triage"],
        category: PickerCategory::SupportTriage,
        title: "이슈 분류",
        role: "새 이슈를 중복 여부, 영향 범위, 우선순위 기준으로 분류하고 라벨 초안을 제안합니다.",
        summary: "비슷한 기존 이슈와 연결해 중복 접수를 줄이고 담당 흐름을 정리합니다.",
        sample_message: "새 이슈 #892는 지난주 #841과 같은 원인으로 보입니다. 통합 여부를 확인해 주세요.",
        sample_note: "라벨 적용과 댓글 게시는 확인 후 실행합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "이슈·지원 우선순위 분류",
            detail: "issue-triage",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "bug_report_intake",
        aliases: &["bug-report-intake"],
        category: PickerCategory::SupportTriage,
        title: "버그 리포트 접수",
        role: "외부 고객 제보에서 재현 환경과 빠진 정보를 추려 확인 요청 초안을 만듭니다.",
        summary: "제보 글에서 OS, 버전, 재현 단계를 구조화하고 빠진 질문만 간결히 정리합니다.",
        sample_message: "재보 #31에서 앱 버전은 확인됐고, 재현 직전 네트워크 전환 여부가 빠져 있습니다.",
        sample_note: "고객 답장은 확인을 거쳐 발송합니다.",
        needs_setup: true,
        bundle_items: &[
            TemplateBundleItem {
                title: "답장 대기 초안 작성",
                detail: "reply-draft-queue",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "Linear · 지원 채널",
                detail: "",
                status: BundleItemStatus::NotConnected,
            },
        ],
    },
    BotTemplateItem {
        id: "feedback_digest",
        aliases: &["feedback-themes"],
        category: PickerCategory::SupportTriage,
        title: "피드백 요약",
        role: "여러 채널에 들어온 사용자 의견을 주제와 빈도별로 묶어 주간 요약을 만듭니다.",
        summary: "반복되는 불편과 요청 수를 원문 인용과 함께 한 화면에 정리합니다.",
        sample_message: "이번 주 상위 요청은 키보드 단축키 안내(14건)와 알림 묶음 설정(9건)입니다.",
        sample_note: "집계에 포함된 원문 출처 링크를 함께 남깁니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "피드백 주제 요약",
            detail: "feedback-themes",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "project_brief",
        aliases: &["status-brief"],
        category: PickerCategory::PlanningDocs,
        title: "프로젝트 브리핑",
        role: "진행 중인 작업과 막힌 지점을 한 장 브리프로 정리합니다.",
        summary: "오늘 바뀐 사항과 사람이 결정해야 할 안건만 추려 짧게 보고합니다.",
        sample_message: "모바일 봇 화면 정합성 작업은 완료됐고, 배포 일정 확정 1건만 결정이 필요합니다.",
        sample_note: "내부 브리프 작성 위주로 안전하게 동작합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "상태 브리핑",
            detail: "status-brief",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "spec_draft",
        aliases: &["spec-format", "docs-upkeep-audit"],
        category: PickerCategory::PlanningDocs,
        title: "스펙 초안",
        role: "아이디어 메모를 목적, 비범위, 수락 기준이 담긴 스펙 문서 초안으로 정리합니다.",
        summary: "빠진 예외 케이스와 결정이 필요한 질문을 먼저 짚어 스펙 초안을 세웁니다.",
        sample_message: "요청하신 초안을 작성했습니다. 오프라인 재시도 횟수 상한은 2가지 안을 비교해 두었습니다.",
        sample_note: "문서 저장과 공유 전에는 항상 검토를 요청합니다.",
        needs_setup: false,
        bundle_items: &[
            TemplateBundleItem {
                title: "스펙 초안 구조화",
                detail: "spec-format",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "문서·코드 정합성 점검",
                detail: "docs-upkeep-audit",
                status: BundleItemStatus::Included,
            },
        ],
    },
    BotTemplateItem {
        id: "backlog_cleanup",
        aliases: &["general-coordination"],
        category: PickerCategory::PlanningDocs,
        title: "백로그 정리",
        role: "오래된 할 일 중 이미 해결됐거나 우선순위가 떨어진 항목을 추려 줍니다.",
        summary: "닫아도 될 작업과 다시 쪼개야 할 작업을 근거와 함께 제안합니다.",
        sample_message: "90일 이상 멈춘 작업 7건 중 3건은 최근 커밋으로 이미 해결된 상태입니다.",
        sample_note: "상태 변경과 아카이브는 승인 뒤 반영합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "범용 작업 조율",
            detail: "general-coordination",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "ops_incident",
        aliases: &["incident-timeline"],
        category: PickerCategory::Ops,
        title: "장애 대응·타임라인",
        role: "경보와 로그를 시간순으로 맞춰 장애 타임라인과 확인 체크리스트를 작성합니다.",
        summary: "급한 장애 상황에서 사실 확인된 시각과 추정 원인을 분리해 기록합니다.",
        sample_message: "09:14 응답 지연 급증 시작, 09:17 워커 풀 포화 기록 확인. 최근 배포는 08:40입니다.",
        sample_note: "외부 공지와 코드 수정 위임은 승인 후 진행합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "장애 타임라인 기록",
            detail: "incident-timeline",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "research_watch",
        aliases: &["research_watch", "research-watch-brief"],
        category: PickerCategory::Ops,
        title: "자료 조사·모니터링",
        role: "허용된 피드와 문서를 훑어 바뀐 부분만 출처와 함께 정리합니다.",
        summary: "지정한 문서와 릴리즈 노트를 비교해 달라진 항목만 추려 브리핑합니다.",
        sample_message: "여섯 곳을 봤고 바뀐 건 세 곳입니다. 나머지는 버전 번호만 올랐습니다.",
        sample_note: "확인된 출처와 링크를 함께 남깁니다.",
        needs_setup: false,
        bundle_items: &[
            TemplateBundleItem {
                title: "리서치·모니터링 브리프",
                detail: "research-watch-brief",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "매일 09:00 피드 확인",
                detail: "",
                status: BundleItemStatus::StartsOff,
            },
        ],
    },
    BotTemplateItem {
        id: "data_analyst",
        aliases: &["data_analyst", "eggbot"],
        category: PickerCategory::Ops,
        title: "데이터 정합·점검",
        role: "표, 지표, 사용량 합계의 어긋난 부분을 찾아 정리하고 원인을 짚습니다.",
        summary: "일별 합계와 비용 추이를 대조해 누락이나 중복 집계를 빠르게 찾습니다.",
        sample_message: "11월 3주차 합계에서 환불 건 2개가 중복 집계돼 14만 원 차이가 났습니다.",
        sample_note: "원본 데이터는 수정하지 않고 보고서만 생성합니다.",
        needs_setup: false,
        bundle_items: &[TemplateBundleItem {
            title: "정합성 대조 점검",
            detail: "data-reconcile",
            status: BundleItemStatus::Included,
        }],
    },
    BotTemplateItem {
        id: "inbox_triage",
        aliases: &["inbox_triage", "email-digest-triage", "meeting-prep-brief"],
        category: PickerCategory::Personal,
        title: "인박스·일정 초안",
        role: "읽지 않은 메일과 오늘 미팅을 훑어 답장 초안과 사전 브리프를 준비합니다.",
        summary: "답장이 필요한 메일만 모으고 초안을 작성하되 직접 발송은 하지 않습니다.",
        sample_message: "오늘 답장이 필요한 메일 3통을 추렸습니다. 14:00 미팅 자료 요약도 함께 준비했습니다.",
        sample_note: "발송 권한 없이 읽기·초안 작성만 수행합니다.",
        needs_setup: true,
        bundle_items: &[
            TemplateBundleItem {
                title: "이메일 핵심 요약",
                detail: "email-digest-triage",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "미팅 사전 브리프",
                detail: "meeting-prep-brief",
                status: BundleItemStatus::Included,
            },
            TemplateBundleItem {
                title: "메일·캘린더",
                detail: "",
                status: BundleItemStatus::NotConnected,
            },
        ],
    },
];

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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AgentChoice {
    pub harness: &'static str,
    pub label: &'static str,
    pub outcome_hint: &'static str,
}

pub const AGENT_CHOICES: [AgentChoice; 3] = [
    AgentChoice {
        harness: "claude",
        label: "Claude",
        outcome_hint: "한도에 걸리면 준비된 다른 제공자로 옮깁니다.",
    },
    AgentChoice {
        harness: "codex",
        label: "Codex",
        outcome_hint: "코드 변경과 검증 중심 작업에 맞춘 에이전트입니다.",
    },
    AgentChoice {
        harness: "agy",
        label: "AGY",
        outcome_hint: "기본 워크스페이스 에이전트 런타임으로 실행합니다.",
    },
];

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
    pub lock_safe_tier: bool,
    pub hosts: Vec<ExecHostChoice>,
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
    pub room_name_composer: ComposerBuffer,
    pub room_starter_composer: ComposerBuffer,
    pub room_mode: RoomMode,
    pub room_member_ids: Vec<String>,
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
            lock_safe_tier: false,
            hosts: vec![ExecHostChoice::local_default()],
            selected_host_id: "local".to_string(),
            selected_agent_harness: AGENT_CHOICES[0].harness.to_string(),
            resolve_host_id: None,
            browser_enabled: false,
            browser_interact: false,
            selected_avatar_preset: 1,
            custom_avatar_seed: None,
            custom_avatar_preview: None,
            accounts: Vec::new(),
            selected_account_id: None,
            room_name_composer: ComposerBuffer::default(),
            room_starter_composer: ComposerBuffer::default(),
            room_mode: RoomMode::Pipeline,
            room_member_ids: Vec::new(),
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
        }
    }

    pub fn set_existing_bots(&mut self, bots: Vec<PickerBotEntry>) {
        self.existing_bots = bots;
        self.ensure_valid_picker_selection();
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
        self.selected_preset = None;
        self.selected_template_id = None;
        self.selected_template_badge_chips.clear();
        self.name_composer.clear();
        self.instructions_composer.clear();
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.lock_safe_tier = false;
        self.link_import_open = false;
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
        self.execution_mode = BotExecutionMode::default();
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(None, tpl.role);
        self.approval_tier = ApprovalTier::AskEveryTime;
        self.lock_safe_tier = true;
        self.link_import_open = false;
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
        let without_scheme = raw.trim_start_matches("https://");
        let tail = without_scheme
            .split('/')
            .rfind(|seg| !seg.trim().is_empty())
            .unwrap_or("link-bot");
        let clean_name = tail
            .trim_end_matches(".json")
            .trim_end_matches(".yaml")
            .trim_end_matches(".yml")
            .replace(['-', '_'], " ");
        let display = if clean_name.trim().is_empty() {
            "링크 봇".to_string()
        } else {
            clean_name
        };
        self.mode = AddBotModalMode::CreateForm;
        self.active_field = AddBotField::Name;
        self.selected_preset = None;
        self.selected_template_id = Some(format!("link:{raw}"));
        self.selected_template_badge_chips = vec![
            ("링크 검증 · 물어보는 상태로".to_string(), StatusTone::Needs),
            ("자동화 · 꺼진 채로".to_string(), StatusTone::Idle),
        ];
        let prefill_name = next_available_display_name(&display, &self.existing_bots);
        self.name_composer.clear();
        self.name_composer
            .replace_text_in_range(None, &prefill_name);
        self.role_composer.clear();
        self.role_composer.replace_text_in_range(
            None,
            &format!("{raw}에서 가져온 구성을 바탕으로 안전하게 작업을 수행합니다."),
        );
        self.approval_tier = ApprovalTier::AskEveryTime;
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
        self.error_message = None;
    }

    pub fn reset(&mut self) {
        self.mode = AddBotModalMode::Picker;
        self.active_tab = AddBotTab::Gallery;
        self.import_state.reset();
        self.editing_bot_id = None;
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
        self.lock_safe_tier = false;
        self.selected_host_id = "local".to_string();
        self.selected_agent_harness = AGENT_CHOICES[0].harness.to_string();
        self.resolve_host_id = None;
        self.browser_enabled = false;
        self.browser_interact = false;
        self.selected_avatar_preset = 1;
        self.custom_avatar_seed = None;
        self.custom_avatar_preview = None;
        self.selected_account_id = None;
        self.room_name_composer.clear();
        self.room_starter_composer.clear();
        self.room_mode = RoomMode::Pipeline;
        self.room_member_ids.clear();
        self.submitting = false;
        self.error_message = None;
        self.ensure_valid_picker_selection();
    }

    pub fn open_create_room(&mut self) {
        self.mode = AddBotModalMode::CreateRoom;
        self.active_field = AddBotField::RoomName;
        self.error_message = None;
        if self.room_member_ids.is_empty() {
            self.room_member_ids = self
                .existing_bots
                .iter()
                .take(2)
                .map(|b| b.bot_id.clone())
                .collect();
        }
    }

    pub fn apply_room_preset(&mut self, idx: usize) {
        let Some(preset) = ROOM_PRESET_STARTERS.get(idx) else {
            return;
        };
        self.room_mode = preset.mode;
        self.room_name_composer.clear();
        self.room_name_composer
            .replace_text_in_range(None, preset.title);
        self.room_starter_composer.clear();
        self.room_starter_composer
            .replace_text_in_range(None, preset.starter);
        self.error_message = None;
    }

    pub fn toggle_room_member(&mut self, bot_id: &str) {
        if let Some(pos) = self.room_member_ids.iter().position(|id| id == bot_id) {
            self.room_member_ids.remove(pos);
        } else {
            self.room_member_ids.push(bot_id.to_string());
        }
        self.error_message = None;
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
        let mode = match self.room_mode {
            RoomMode::Standup => RoomMode::Standup,
            _ => RoomMode::Pipeline,
        };
        let starter = self.room_starter_composer.text().trim();
        let starter_prompt = (!starter.is_empty()).then(|| starter.to_string());
        let coordinator_bot_id = self.room_member_ids.first().cloned();
        Ok(CreateRoomRequest {
            room_id: None,
            name,
            mode: mode.as_str().to_string(),
            coordinator_bot_id,
            member_bot_ids: self.room_member_ids.clone(),
            max_hops: (mode == RoomMode::Pipeline).then_some(6),
            starter_prompt,
        })
    }

    pub fn effective_avatar_seed(&self) -> String {
        self.custom_avatar_seed
            .clone()
            .unwrap_or_else(|| format!("preset:{}", self.selected_avatar_preset % 7))
    }

    pub fn sync_accounts(&mut self, accounts: Vec<ProviderAccountWithStatus>) {
        self.accounts = accounts;
        if let Some(aid) = &self.selected_account_id
            && !self
                .accounts
                .iter()
                .any(|a| a.account.enabled && a.account.archived_at.is_none() && &a.account.id == aid)
        {
            self.selected_account_id = None;
        }
    }

    pub fn cycle_account(&mut self) {
        let active: Vec<String> = self
            .accounts
            .iter()
            .filter(|a| a.account.enabled && a.account.archived_at.is_none())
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
        let instructions = self.instructions_composer.text();
        let tier = if self.lock_safe_tier {
            ApprovalTier::AskEveryTime
        } else {
            self.approval_tier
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
        Ok(CreateBotRequest {
            slug,
            display_name,
            kind: "specialist".to_string(),
            role,
            autonomy_level: tier.autonomy_level(),
            instructions_md: (!instructions.trim().is_empty()).then(|| instructions.to_string()),
            execution_mode: Some(self.execution_mode.as_str().to_string()),
            origin_template_id: self.selected_template_id.clone(),
            exec_host_id: Some(self.selected_host_id.clone()),
            agent_harness: Some(self.selected_agent_harness.clone()),
            capabilities,
            avatar_seed: Some(self.effective_avatar_seed()),
        })
    }

    fn deep_drill_slug_available(&self) -> bool {
        !self
            .existing_bots
            .iter()
            .any(|bot| bot.slug == DEEP_DRILL_SLUG)
    }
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
        existing
            .iter()
            .any(|bot| bot.slug.trim().eq_ignore_ascii_case(candidate))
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
pub type CloseAddBotHandler = Arc<dyn Fn() + Send + Sync>;
pub type OpenBotHandler = Arc<dyn Fn(String) + Send + Sync>;

pub struct AddBotModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddBotModalState,
    cursor_blink: CursorBlink,
    list_scroll: ScrollHandle,
    detail_scroll: ScrollHandle,
    form_scroll: ScrollHandle,
    import_scroll: ScrollHandle,
    field_bounds: [Option<Bounds<Pixels>>; 11],
    field_caret_x: [Option<Pixels>; 11],
    instructions_layout: Option<Rc<InstructionsLayout>>,
    instructions_scroll: Option<Pixels>,
    on_save_instructions: Option<Arc<dyn Fn(String, String) + Send + Sync>>,
    on_submit: SubmitBotHandler,
    on_create_room: Option<CreateRoomHandler>,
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
            field_bounds: [None; 11],
            field_caret_x: [None; 11],
            instructions_layout: None,
            instructions_scroll: None,
            on_save_instructions: None,
            on_submit,
            on_create_room: None,
            on_close,
            on_open_bot: None,
            import_handlers: AddBotImportHandlers::default(),
        }
    }

    pub fn set_on_save_instructions(&mut self, handler: Arc<dyn Fn(String, String) + Send + Sync>) {
        self.on_save_instructions = Some(handler);
    }

    pub fn open_instructions_editor(&mut self, bot_id: String, instructions: &str) {
        self.state.reset();
        self.state.mode = AddBotModalMode::EditInstructions;
        self.state.active_field = AddBotField::Instructions;
        self.state.editing_bot_id = Some(bot_id);
        self.state
            .instructions_composer
            .replace_text_in_range(None, instructions);
        self.state.instructions_composer.set_cursor_utf8(0);
        self.instructions_scroll = None;
        self.instructions_layout = None;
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

    fn handle_instructions_shortcut(&mut self, key: &str, cx: &mut Context<Self>) {
        match key {
            "a" => self.state.instructions_composer.select_all(),
            "c" | "x" => {
                if let Some(text) = self.state.instructions_composer.selected_text() {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    if key == "x" {
                        self.state
                            .instructions_composer
                            .replace_text_in_range(None, "");
                        self.handle_composer_changed();
                    }
                }
            }
            "enter" if self.state.mode == AddBotModalMode::EditInstructions => {
                self.save_instructions(cx);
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
                let url = self.state.import_state.url_composer.text().trim().to_string();
                if url.is_empty() {
                    self.state.import_state.preview_loading = false;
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
        };
        let is_active = self.state.active_field == field;
        div()
            .id(gpui::SharedString::from(format!("add-bot-field-{field:?}")))
            .w_full()
            .flex_shrink_0()
            .rounded_xl()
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
        if instructions_active && self.state.submitting {
            return;
        }
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            if instructions_active && !self.state.instructions_composer.is_composing() {
                self.handle_instructions_shortcut(&ks.key, cx);
            }
            return;
        }
        if instructions_active && matches!(ks.key.as_str(), "up" | "down") {
            if !self.state.instructions_composer.is_composing()
                && let Some(layout) = &self.instructions_layout
            {
                let offset = if ks.key == "up" { -1.0 } else { 1.0 };
                let target =
                    gpui::point(layout.caret.x, layout.caret.y + layout.line_height * offset);
                let index = layout.index_at(target);
                self.state.instructions_composer.set_cursor_utf8(index);
                self.instructions_scroll = None;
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
                        let fields = [
                            AddBotField::Name,
                            AddBotField::Role,
                            AddBotField::Instructions,
                        ];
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
                    _ if instructions_active => {
                        self.state.instructions_composer.insert_newline();
                        self.handle_composer_changed();
                        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    }
                    AddBotModalMode::EditInstructions => {}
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
                                        self.state.apply_template(tpl);
                                        self.focus_handle.focus(window);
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
            let text = if self.state.active_field == AddBotField::Instructions {
                if self.state.submitting {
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
                size(px(12.0), layout.line_height),
            ));
        }
        let idx = self.state.active_field.index();
        let (bounds, caret_x) = (self.field_bounds[idx], self.field_caret_x[idx]);
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(12.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(9.0)),
            size(px(12.0), px(20.0)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        if self.state.active_field != AddBotField::Instructions {
            return None;
        }
        let index = self.instructions_layout.as_ref()?.index_at(point);
        Some(
            self.state
                .instructions_composer
                .range_to_utf16(&(index..index))
                .start,
        )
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
        style.size.height = px(self.pad_y * 2.0 + 18.0).into();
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
        let display_text: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4)
        } else {
            rgb(self.palette.fg)
        };
        let mut style = window.text_style();
        style.color = color.into();
        style.font_size = px(12.5).into();
        let len = display_text.len();
        let mut runs = Vec::new();
        if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(len);
            let m_end = marked.end.min(len);
            if m_start > 0 {
                runs.push(style.to_run(m_start));
            }
            if m_end > m_start {
                let mut m_style = style.clone();
                m_style.underline = Some(UnderlineStyle {
                    thickness: px(1.5),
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
            .shape_line(display_text, px(12.5), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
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
            let origin = gpui::point(
                bounds.left() + px(self.pad_x),
                bounds.top() + px(self.pad_y),
            );
            let _ = line.paint(origin, px(18.0), window, cx);
            if self.is_active && self.modal_focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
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
    fn layout_instructions(
        &self,
        bounds: Bounds<Pixels>,
        palette: &'static ThemePalette,
        window: &mut Window,
    ) -> InstructionsLayout {
        let composer = &self.state.instructions_composer;
        let text = composer.text();
        let display: SharedString = if text.is_empty() {
            "작업 방식이나 프롬프트를 입력하세요".into()
        } else {
            text.to_string().into()
        };
        let pad_x = px(space::S3U);
        let pad_y = px(space::S2U);
        let line_height = px(type_scale::LH_UI);
        let viewport = Bounds::new(
            gpui::point(bounds.left() + pad_x, bounds.top() + pad_y),
            size(
                (bounds.size.width - pad_x * 2.0).max(px(1.0)),
                bounds.size.height - pad_y * 2.0,
            ),
        );
        let runs = build_composer_text_runs(
            display.len(),
            text.is_empty(),
            composer.marked_range().as_ref(),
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
        let content_height = lines.iter().fold(px(0.0), |height, line| {
            height + line.size(line_height).height
        });
        let max_scroll = (content_height - viewport.size.height).max(px(0.0));
        let caret = compute_wrapped_caret(
            text,
            composer.selected_range().end,
            &lines,
            viewport.origin,
            line_height,
        );
        let scroll = self.instructions_scroll.map_or_else(
            || {
                clamp_composer_scroll(
                    caret.y,
                    content_height,
                    viewport.top(),
                    viewport.bottom(),
                    line_height,
                    self.instructions_layout
                        .as_ref()
                        .map_or(px(0.0), |layout| layout.scroll),
                )
            },
            |scroll| scroll.clamp(px(0.0), max_scroll),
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

    fn render_instructions_input(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let active = self.state.active_field == AddBotField::Instructions;
        let editable = active && !self.state.submitting;
        let modal = cx.entity();
        let paint_modal = modal.clone();
        let editor = gpui::canvas(
            move |bounds, window, cx| {
                let layout = Rc::new(modal.read(cx).layout_instructions(bounds, palette, window));
                modal.update(cx, |this, _| {
                    this.instructions_layout = Some(layout.clone())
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
                let composer = paint_modal.read(cx).state.instructions_composer.clone();
                window.with_content_mask(
                    Some(gpui::ContentMask {
                        bounds: layout.viewport,
                    }),
                    |window| {
                        if active && focus.is_focused(window) {
                            paint_wrapped_selection(
                                composer.text(),
                                &composer.selected_range(),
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
                                Bounds::new(layout.caret, size(px(2.0), layout.line_height)),
                                rgb(palette.term_cursor),
                            ));
                        }
                    },
                );
            },
        )
        .w_full()
        .h(px(type_scale::LH_UI * 6.0 + space::S2U * 2.0));

        div()
            .id("bot-instructions-input")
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
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    if this.state.submitting {
                        return;
                    }
                    this.switch_field(AddBotField::Instructions, window, cx);
                    if let Some(layout) = &this.instructions_layout {
                        this.state
                            .instructions_composer
                            .set_cursor_utf8(layout.index_at(event.position));
                    }
                    this.instructions_scroll = None;
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &gpui::ScrollWheelEvent, _, cx| {
                if let Some(layout) = &this.instructions_layout {
                    let next_scroll = (layout.scroll
                        - event.delta.pixel_delta(layout.line_height).y)
                        .clamp(px(0.0), layout.max_scroll);
                    if next_scroll != layout.scroll {
                        this.instructions_scroll = Some(next_scroll);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .child(editor)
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
            .rounded(px(radius::PILL))
            .px_2()
            .py_1()
            .bg(rgb(if selected { palette.s3 } else { palette.s2 }))
            .hover(|style| style.bg(rgb(palette.s3)))
            .border_1()
            .border_color(if selected {
                palette.active_border()
            } else {
                rgba(palette.line)
            })
            .text_xs()
            .text_color(rgb(palette.fg))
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

    fn render_edit_instructions(
        &self,
        caret_visible: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let submitting = self.state.submitting;
        let (action_bg, action_fg) = primary_action_style(palette, !submitting);
        let on_close = self.on_close.clone();
        div()
            .id("edit-bot-instructions")
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .w_full()
            .max_w(px(560.0))
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("상세 지침 · 프롬프트"),
            )
            .child(self.render_instructions_input(caret_visible, palette, cx))
            .when_some(self.state.error_message.clone(), |dialog, error| {
                dialog.child(div().text_xs().text_color(rgb(palette.failed)).child(error))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(
                        div()
                            .id("cancel-bot-instructions")
                            .px_3()
                            .py_1p5()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|style| style.bg(rgb(palette.s3)))
                            .text_xs()
                            .text_color(rgb(palette.fg2))
                            .when(!submitting, |button| {
                                button.cursor_pointer().on_click(move |_, _, _| on_close())
                            })
                            .child("취소"),
                    )
                    .child(
                        div()
                            .id("save-bot-instructions")
                            .px_3()
                            .py_1p5()
                            .rounded(px(radius::MD))
                            .bg(action_bg)
                            .text_xs()
                            .text_color(action_fg)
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
        viewport_height: Pixels,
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
            .gap_2()
            .px_5()
            .py_3p5()
            .border_b_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child("봇 고르기"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(self.render_quick_preset(0, &BOT_QUICK_PRESETS[0], palette, cx))
                    .child(
                        div()
                            .id("add-bot-curated-packs-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(AddBotTab::Gallery, window, cx);
                            }))
                            .child("큐레이션 팩"),
                    )
                    .child(
                        div()
                            .id("add-bot-from-link-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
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
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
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
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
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
                            .px_2()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_xs()
                            .text_color(rgb(palette.fg3))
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
            .gap_1p5()
            .px_3()
            .pt_2p5()
            .pb_2();
        for (idx, cat) in PickerCategory::ALL.iter().copied().enumerate() {
            let active = self.state.selected_category == cat;
            category_chips = category_chips.child(
                div()
                    .id(("picker-cat-chip", idx))
                    .px_2p5()
                    .py_1()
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
                    .text_size(px(11.0))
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
            .gap_1()
            .px_2p5()
            .py(px(8.0));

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
                    .px_1p5()
                    .pt_1p5()
                    .pb_1()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg4))
                    .child(my_header),
            );
            if filtered_bots.is_empty() {
                left_items = left_items.child(
                    div()
                        .mx_1()
                        .p_2p5()
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(11.5))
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
                            .gap_2()
                            .px_2p5()
                            .py_2()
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
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(palette.fg))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(bot.name.clone()),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(palette.fg4))
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .child(status_line),
                                    ),
                            )
                            .child(div().size(px(6.0)).rounded_full().bg(rgb(pip_hex))),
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
                    .px_1p5()
                    .pt_2p5()
                    .pb_1()
                    .text_size(px(10.5))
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
                        .mb_1()
                        .p_2p5()
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg2))
                                .child(hint.primary),
                        )
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .text_size(px(10.5))
                                .text_color(rgb(palette.fg3))
                                .child(hint.secondary),
                        )
                        .child(
                            div()
                                .id("picker-coding-curated-cta")
                                .mt_0p5()
                                .w_full()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1p5()
                                .px_2p5()
                                .py_1p5()
                                .rounded(px(radius::MD))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(10.5))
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
                    .gap_2()
                    .px_2p5()
                    .py_1p5()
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
                            .gap_2()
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
                                    .text_size(px(12.0))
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
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(radius::PILL))
                            .bg(palette.tint_bg(palette.ember))
                            .border_1()
                            .border_color(palette.tint_border(palette.ember))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.ember))
                            .whitespace_nowrap()
                            .child("이미 있음"),
                    );
                } else if tpl.needs_setup {
                    row = row.child(
                        div()
                            .flex_shrink_0()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(10.0))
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
                    .mx_1()
                    .mt_2()
                    .p_3()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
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
            .w(px(292.0))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgba(palette.line))
            .child(
                div().flex_shrink_0().px_3().pt_3().child(
                    div()
                        .id("add-bot-search-input")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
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
            .max_w(px(800.0))
            .max_h((viewport_height - px(space::S6U * 2.0)).clamp(px(0.0), px(680.0)))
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
                    .px_5()
                    .py_3()
                    .bg(rgb(palette.sunk))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("링크에서 봇 패키지 가져오기"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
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
                            .gap_2()
                            .child(
                                div()
                                    .id("add-bot-link-input")
                                    .flex_1()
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
                                    .px_3()
                                    .py_2()
                                    .rounded_lg()
                                    .bg(link_bg)
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(link_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        if let Err(err) = this.state.apply_link_url() {
                                            this.state.error_message = Some(err);
                                        } else {
                                            this.focus_handle.focus(window);
                                        }
                                        cx.notify();
                                    }))
                                    .child("가져오기"),
                            ),
                    )
                    .when_some(self.state.error_message.as_ref(), |d, err| {
                        d.child(
                            div()
                                .px_2p5()
                                .py_1p5()
                                .rounded_md()
                                .bg(danger_bg)
                                .border_1()
                                .border_color(danger_border)
                                .text_xs()
                                .text_color(danger_fg)
                                .child(err.clone()),
                        )
                    }),
            );
        }

        root.child(
            div()
                .h(px(530.0))
                .w_full()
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
            .px_5()
            .py(px(20.0))
            .flex()
            .flex_col()
            .gap_3p5();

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
                                .gap_3()
                                .child(render_resolved_bot_avatar(
                                    &resolved,
                                    palette,
                                    Some(pip_hex),
                                    40.0,
                                    palette.s1,
                                ))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_sm()
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(bot.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette.fg4))
                                                .child(format!("내 봇 · {}", bot.status_summary())),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .id("picker-open-my-bot")
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .px_3()
                                        .py_1p5()
                                        .rounded_lg()
                                        .bg(open_bg)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(open_fg)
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
                                        .px_3()
                                        .py_1p5()
                                        .rounded_lg()
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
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
                                .text_size(px(10.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("지금 하는 일"),
                        );

                    let mut doing_card = div()
                        .p_3()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.sunk))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap_1p5();
                    if bot.active_runs.is_empty() {
                        doing_card = doing_card
                            .child(div().text_xs().text_color(rgb(palette.fg3)).child(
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
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .size(px(6.0))
                                                    .rounded_full()
                                                    .bg(rgb(dot_color)),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette.fg))
                                                    .overflow_hidden()
                                                    .whitespace_nowrap()
                                                    .child(run.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(10.5))
                                            .text_color(rgb(palette.fg4))
                                            .child(run.state_label.clone()),
                                    ),
                            );
                        }
                    }
                    detail = detail.child(doing_card).child(
                        div()
                            .text_size(px(10.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg4))
                            .child("마지막 대화"),
                    );

                    let last_msg_card = div()
                        .p_3()
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg3))
                                .child(match &bot.last_message {
                                    Some(msg) => format!("{} · {}", bot.name, msg.timestamp_label),
                                    None => format!("{} · 대화 기록", bot.name),
                                }),
                        )
                        .child(div().text_xs().text_color(rgb(palette.fg2)).child(
                            match &bot.last_message {
                                Some(msg) => msg.preview.clone(),
                                None => "아직 주고받은 대화가 없습니다.".to_string(),
                            },
                        ));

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
                                .text_size(px(10.5))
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
                                .text_xs()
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
                                .p_3()
                                .rounded(px(radius::LG))
                                .bg(palette.tint_bg(palette.needs))
                                .border_1()
                                .border_color(palette.tint_border(palette.needs))
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_xs()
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
                                        .px_2p5()
                                        .py_1()
                                        .rounded_md()
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_xs()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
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
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_3()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .flex_1()
                                        .min_w_0()
                                        .child(bot_character_avatar(
                                            avatar_idx,
                                            palette.agent_color(avatar_idx),
                                            None,
                                            40.0,
                                            palette.s1,
                                        ))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .flex()
                                                .flex_col()
                                                .gap_0p5()
                                                .child(
                                                    div()
                                                        .text_sm()
                                                        .font_weight(FontWeight::BOLD)
                                                        .text_color(rgb(palette.fg))
                                                        .child(tpl.title),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.0))
                                                        .text_color(rgb(palette.fg4))
                                                        .child(format!(
                                                            "{} · AgentFlow 제공",
                                                            tpl.category.label()
                                                        )),
                                                ),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("picker-use-template-btn")
                                        .flex_shrink_0()
                                        .px_3()
                                        .py_1p5()
                                        .rounded_lg()
                                        .bg(use_bg)
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(use_fg)
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.state.apply_template(&tpl_clone);
                                            this.focus_handle.focus(window);
                                            cx.notify();
                                        }))
                                        .child("이 템플릿 쓰기"),
                                ),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.fg2))
                                .child(tpl.summary),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg4))
                                .child("첫 메시지는 이렇게 옵니다"),
                        )
                        .child(
                            div()
                                .p_3()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg3))
                                        .child(format!("{} · 이 대화에서", tpl.title)),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.fg2))
                                        .child(tpl.sample_message),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette.fg3))
                                        .child(tpl.sample_note),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(palette.fg4))
                                .child("실제 결과가 아니라 예시입니다. 무엇을 보게 될지 설치 전에 보여 줍니다."),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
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
                                .text_xs()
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
                .text_xs()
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

        let mut host_list = div().flex().flex_col().gap_1();
        for (idx, host) in self.state.hosts.iter().enumerate() {
            let selected = self.state.selected_host_id == host.host_id;
            let host_id = host.host_id.clone();
            let is_resolving = self.state.resolve_host_id.as_deref() == Some(&host.host_id);
            let mut row = div()
                .id(("add-bot-host-row", idx))
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py_2()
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
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .flex_1()
                        .min_w_0()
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
                                        .text_xs()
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
                                        .text_size(px(10.5))
                                        .text_color(rgb(palette.fg4))
                                        .child(
                                            host.blocked_reason
                                                .clone()
                                                .unwrap_or_else(|| host.subtitle.clone()),
                                        ),
                                ),
                        ),
                );
            if host.is_default {
                row = row.child(
                    div()
                        .px_2()
                        .py_0p5()
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(10.0))
                        .text_color(rgb(palette.fg3))
                        .child("기본"),
                );
            } else if !host.available {
                let resolve_id = host.host_id.clone();
                row = row.child(
                    div()
                        .id(("resolve-host-btn", idx))
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_size(px(10.5))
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
            }
            host_list = host_list.child(row);
            if is_resolving && let Some(hint) = &host.resolve_hint {
                host_list = host_list.child(
                    div()
                        .px_3()
                        .py_1p5()
                        .rounded_md()
                        .bg(rgb(palette.bg))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg3))
                        .child(hint.clone()),
                );
            }
        }

        let mut agent_row = div().flex().items_center().gap_1p5();
        for (idx, agent) in AGENT_CHOICES.iter().enumerate() {
            let active = self.state.selected_agent_harness == agent.harness;
            let harness = agent.harness;
            agent_row = agent_row.child(
                div()
                    .id(("add-bot-agent", idx))
                    .flex_1()
                    .py_1p5()
                    .px_2p5()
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
                    .text_xs()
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
                        this.state.selected_agent_harness = harness.to_string();
                        cx.notify();
                    }))
                    .child(agent.label),
            );
        }
        let selected_agent_hint = AGENT_CHOICES
            .iter()
            .find(|a| a.harness == self.state.selected_agent_harness)
            .map(|a| a.outcome_hint)
            .unwrap_or(AGENT_CHOICES[0].outcome_hint);

        let mut tier_row = div()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
            .rounded(px(radius::MD))
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(rgba(palette.line));
        for (idx, tier) in ApprovalTier::ALL.iter().copied().enumerate() {
            let active = selected_tier == tier;
            tier_row = tier_row.child(
                div()
                    .id(("add-bot-tier", idx))
                    .flex_1()
                    .px_2()
                    .py_1p5()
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
                    .text_center()
                    .text_size(px(11.0))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else if self.state.lock_safe_tier {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg3)
                    })
                    .when(!self.state.lock_safe_tier, |d| {
                        d.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.state.approval_tier = tier;
                                cx.notify();
                            }))
                    })
                    .child(tier.label()),
            );
        }

        let avatar_preview = if let Some(img_arc) = &self.state.custom_avatar_preview {
            render_custom_avatar_image(img_arc, palette, None, 52.0, palette.s1)
        } else {
            render_resolved_bot_avatar(
                &ResolvedBotAvatar::Preset(self.state.selected_avatar_preset % 7),
                palette,
                None,
                52.0,
                palette.s1,
            )
        };

        let mut avatar_selector_row = div()
            .flex()
            .flex_wrap()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0));
        for idx in 0..7usize {
            let active = self.state.custom_avatar_seed.is_none()
                && (self.state.selected_avatar_preset % 7) == idx;
            avatar_selector_row = avatar_selector_row.child(
                div()
                    .id(("add-bot-avatar-preset", idx))
                    .size(px(34.0))
                    .flex_shrink_0()
                    .rounded_full()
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
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.selected_avatar_preset = idx;
                        this.state.custom_avatar_seed = None;
                        this.state.custom_avatar_preview = None;
                        this.state.error_message = None;
                        cx.notify();
                    }))
                    .child(render_resolved_bot_avatar(
                        &ResolvedBotAvatar::Preset(idx),
                        palette,
                        None,
                        24.0,
                        palette.s1,
                    )),
            );
        }
        let custom_avatar_active = self.state.custom_avatar_seed.is_some();
        avatar_selector_row = avatar_selector_row.child(
            div()
                .id("add-bot-upload-avatar")
                .h(px(34.0))
                .flex_shrink_0()
                .px_3()
                .rounded_full()
                .bg(if custom_avatar_active {
                    rgb(palette.s2)
                } else {
                    rgb(palette.sunk)
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(if custom_avatar_active {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .flex()
                .items_center()
                .gap_1p5()
                .text_xs()
                .font_weight(if custom_avatar_active {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .text_color(if custom_avatar_active {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg2)
                })
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_avatar_image_picker(cx);
                }))
                .child(icon_svg(
                    IconName::Pencil,
                    12.0,
                    Hsla::from(rgb(if custom_avatar_active {
                        palette.fg
                    } else {
                        palette.fg3
                    })),
                ))
                .child("+ 이미지 추가"),
        );

        let mut quick_presets = div().flex().flex_wrap().gap_1();
        for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
            quick_presets = quick_presets.child(self.render_quick_preset(idx, preset, palette, cx));
        }

        let mut form_body = div()
            .w_full()
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(quick_presets)
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap_3p5()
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
                                    .right(px(-2.0))
                                    .bottom(px(-2.0))
                                    .size(px(18.0))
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
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("이름"),
                            )
                            .child(
                                div()
                                    .id("add-bot-name-input")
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
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("캐릭터"),
                    )
                    .child(avatar_selector_row),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("무엇을 하는 봇인가요"),
                    )
                    .child(
                        div()
                            .id("add-bot-role-input")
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
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg4))
                            .child("봇의 역할을 간단히 설명해 주세요."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("실행 모드"),
                    )
                    .child(render_bot_execution_selector(
                        self.state.execution_mode,
                        !submitting,
                        palette,
                        cx.listener(|this, mode: &BotExecutionMode, _, cx| {
                            this.state.execution_mode = *mode;
                            cx.notify();
                        }),
                    ))
                    .when(show_mention_hint, |section| {
                        section.child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette.fg3))
                                .child(DEEP_DRILL_MENTION_HINT),
                        )
                    }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("상세 지침 · 프롬프트 (선택)"),
                    )
                    .child(self.render_instructions_input(caret_visible, palette, cx)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("어디서 돌까요"),
                    )
                    .child(host_list)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg4))
                            .child("봇이 쓰는 파일과 터미널이 이 기기에 생깁니다."),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("어느 에이전트로"),
                    )
                    .child(agent_row)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg4))
                            .child(selected_agent_hint),
                    ),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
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
                    .gap_1p5()
                    .p_2p5()
                    .rounded_lg()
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
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .child("내장 브라우저"),
                            )
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_full()
                                    .bg(rgb(palette.s2))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(10.0))
                                    .text_color(rgb(palette.fg3))
                                    .child("로컬 · 클라우드 지원"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("add-bot-browser-read")
                                    .flex_1()
                                    .px_2p5()
                                    .py_1p5()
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
                                    .text_xs()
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
                                    .px_2p5()
                                    .py_1p5()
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
                                    .text_xs()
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
            .when(!self.state.accounts.is_empty(), |body| {
                let acct_label = self.state.selected_account_label();
                body.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child("기본 실행 계정"),
                        )
                        .child(
                            div()
                                .id("add-bot-cycle-account")
                                .px_2p5()
                                .py_1()
                                .rounded_md()
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_xs()
                                .text_color(rgb(palette.fg))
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
            let mut chips = div().w_full().flex_shrink_0().flex().flex_wrap().gap_1p5();
            for (label, tone) in &self.state.selected_template_badge_chips {
                let color_hex = palette.tone_hex(*tone);
                chips = chips.child(
                    div()
                        .px_2p5()
                        .py_0p5()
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
                        .text_size(px(11.0))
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
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let form_scroll = crate::ui_components::render_block_scroll_viewport(
            "add-bot-create-scroll",
            &self.form_scroll,
            form_body,
        );

        let card = div()
            .id("add-bot-modal")
            .relative()
            .key_context("AddBotModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(680.0))
            .h(px(680.0))
            .max_h_full()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("새 봇"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded(px(radius::PILL))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(11.0))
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
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_xs()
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
                .items_center()
                .justify_between()
                .gap_2()
                .pt_2()
                .child(
                    div()
                        .id("add-bot-back-to-templates")
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1p5()
                        .rounded_lg()
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .text_xs()
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.state.mode = AddBotModalMode::Picker;
                            this.switch_field(AddBotField::Search, window, cx);
                        }))
                        .child("템플릿에서"),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(palette.fg4))
                                .child("바깥에 남기는 동작마다 물어보는 상태로 만들어집니다"),
                        )
                        .child(
                            div()
                                .id("add-bot-submit")
                                .px_3p5()
                                .py_1p5()
                                .rounded_lg()
                                .bg(action_bg)
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.submit(cx);
                                }))
                                .child(if submitting {
                                    "만드는 중…"
                                } else {
                                    "만들기"
                                }),
                        ),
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
        let can_approve = self.state.import_state.can_approve();
        let on_close_header = self.on_close.clone();
        let (action_bg, action_fg) = primary_action_style(palette, can_approve);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut tab_bar = div()
            .flex()
            .items_center()
            .gap_1()
            .p_1()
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
                    .px_2()
                    .py_1p5()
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
                    .text_xs()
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
            .w(px(720.0))
            .max_h(px(680.0))
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("봇 가져오기 · 큐레이션 팩"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("import-back-picker")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_xs()
                                    .text_color(rgb(palette.fg2))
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
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_xs()
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(move |_, _, _| on_close_header())
                                    .child("✕"),
                            ),
                    ),
            )
            .child(tab_bar.flex_shrink_0());

        let mut import_scroll_body = div()
            .w_full()
            .py(px(8.0))
            .flex()
            .flex_col()
            .gap_3();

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
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        card = card.child(crate::ui_components::render_block_scroll_viewport(
            "add-bot-import-scroll",
            &self.import_scroll,
            import_scroll_body,
        ));

        let footer_hint = match active_tab {
            AddBotTab::Import => "안전 미리보기 후 차단 항목이 없을 때만 승인할 수 있습니다",
            AddBotTab::Gallery | AddBotTab::Create => {
                "카드를 선택하면 읽기 전용 안전 요약이 표시됩니다 · Esc 돌아가기"
            }
        };

        card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .pt_2()
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(palette.fg4))
                        .child(footer_hint),
                )
                .child(
                    div()
                        .id("add-bot-import-approve")
                        .px_3p5()
                        .py_1p5()
                        .rounded_lg()
                        .bg(action_bg)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(action_fg)
                        .when(can_approve, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_import_commit(cx);
                            }))
                        })
                        .child(if submitting { "설치 중…" } else { "승인" }),
                ),
        )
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
        let can_submit = !self.state.submitting
            && !self.state.room_name_composer.text().trim().is_empty()
            && !self.state.room_member_ids.is_empty();
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);

        let mut presets_row = div().w_full().flex_shrink_0().flex().flex_wrap().gap_1p5();
        for (ix, preset) in ROOM_PRESET_STARTERS.iter().enumerate() {
            presets_row = presets_row.child(
                div()
                    .id(("add-room-preset", ix))
                    .px_2p5()
                    .py_1()
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_xs()
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.state.apply_room_preset(ix);
                        this.focus_handle.focus(window);
                        cx.notify();
                    }))
                    .child(preset.title),
            );
        }

        let mut mode_row = div().w_full().flex_shrink_0().flex().gap_2();
        for (ix, (mode, desc)) in [
            (
                RoomMode::Pipeline,
                "정해진 순서로 한 봇씩 턴을 넘기며 최대 6홉 안에서 마칩니다.",
            ),
            (
                RoomMode::Standup,
                "참여 봇이 순서대로 한 번씩 현황을 공유하고 자동 완료됩니다.",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let active = self.state.room_mode == mode;
            mode_row = mode_row.child(
                div()
                    .id(("add-room-mode", ix))
                    .flex_1()
                    .p_2p5()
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
                    .gap_1()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.room_mode = mode;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active {
                                rgb(palette.fg)
                            } else {
                                rgb(palette.fg2)
                            })
                            .child(mode.display_label()),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg3))
                            .child(desc),
                    ),
            );
        }

        let mut members_box = div().w_full().flex_shrink_0().flex().flex_wrap().gap_1p5();
        if self.state.existing_bots.is_empty() {
            members_box = members_box.child(
                div()
                    .w_full()
                    .p_2p5()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("등록된 봇이 없습니다. 먼저 봇을 추가한 뒤 그룹 대화를 만들 수 있습니다."),
            );
        } else {
            for (ix, bot) in self.state.existing_bots.iter().enumerate() {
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
                members_box = members_box.child(
                    div()
                        .id(("add-room-member", ix))
                        .px_2p5()
                        .py_1()
                        .rounded(px(radius::PILL))
                        .bg(if selected {
                            rgb(palette.s3)
                        } else {
                            rgb(palette.s2)
                        })
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(if selected {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_xs()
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
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.toggle_room_member(&bot_id);
                            cx.notify();
                        }))
                        .child(label),
                );
            }
        }

        let mut form_body = div()
            .w_full()
            .py(px(6.0))
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("빠른 프리셋"),
                    )
                    .child(presets_row),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("그룹 대화 이름"),
                    )
                    .child(self.render_input_box(
                        AddBotField::RoomName,
                        "예: 버그 조사 → 코딩 → 릴리스",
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
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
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
                    .gap_1p5()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("참여 봇 (누른 순서대로 발언)"),
                    )
                    .child(members_box),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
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
                div()
                    .flex_shrink_0()
                    .px_3()
                    .py_2()
                    .rounded_lg()
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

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
            .w(px(680.0))
            .max_h(px(680.0))
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p_5()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child("그룹 대화 만들기"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .id("room-back-picker")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_xs()
                                    .text_color(rgb(palette.fg2))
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
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_xs()
                                    .text_color(rgb(palette.fg3))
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
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .pt_2()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(palette.fg4))
                            .child("순환 방지를 위해 최대 6홉 또는 1회 순회 후 자동 멈춥니다"),
                    )
                    .child(
                        div()
                            .id("add-room-submit")
                            .px_3p5()
                            .py_1p5()
                            .rounded_lg()
                            .bg(action_bg)
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(action_fg)
                            .when(can_submit, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_room(cx);
                                }))
                            })
                            .child(if self.state.submitting {
                                "만드는 중…"
                            } else {
                                "그룹 대화 만들기"
                            }),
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
        .px_3()
        .py_2()
        .when(with_top_border, |d| {
            d.border_t_1().border_color(rgba(palette.line))
        })
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette.fg2))
                        .child(title.to_string()),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(
                        div()
                            .text_size(px(10.5))
                            .text_color(rgb(palette.fg4))
                            .child(detail.to_string()),
                    )
                }),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(status_hex))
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
            AddBotModalMode::CreateForm => self.render_create_form(caret_visible, palette, cx),
            AddBotModalMode::EditInstructions => {
                self.render_edit_instructions(caret_visible, palette, cx)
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
    fn quick_presets_populate_korean_fields_and_valid_slugs() {
        assert_eq!(BOT_QUICK_PRESETS.len(), 8);
        for (idx, preset) in BOT_QUICK_PRESETS.iter().enumerate() {
            let mut state = AddBotModalState::default();
            state.apply_preset(idx);
            state.approval_tier = ApprovalTier::DraftOnly;
            let req = state.build_request().expect("preset request");
            assert_eq!(req.display_name, preset.display_name);
            assert_eq!(req.role, preset.role);
            assert_eq!(req.autonomy_level, 1);
            assert_eq!(req.execution_mode.as_deref(), Some(preset.execution_mode));
            assert_eq!(
                req.instructions_md.as_deref(),
                Some(preset.default_instructions).filter(|text| !text.is_empty())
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
        assert!(standard.instructions_md.is_none());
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
        state.name_composer.replace_text_in_range(None, "브라우저 봇");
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

        state.selected_avatar_preset = 10;
        assert_eq!(state.effective_avatar_seed(), "preset:3");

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

        state.apply_room_preset(1);
        assert_eq!(state.room_mode, RoomMode::Standup);
        state.toggle_room_member("bot-a");
        assert_eq!(state.room_member_ids, vec!["bot-b"]);
        state.toggle_room_member("bot-a");
        assert_eq!(state.room_member_ids, vec!["bot-b", "bot-a"]);

        let req_standup = state.build_room_request().expect("standup room");
        assert_eq!(req_standup.mode, "standup");
        assert_eq!(req_standup.max_hops, None);
        assert_eq!(req_standup.member_bot_ids, vec!["bot-b", "bot-a"]);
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
        let manual_dup = state.build_request().expect("manual duplicate auto-numbered");
        assert_eq!(manual_dup.display_name, "딥 드릴 3");
        assert_eq!(manual_dup.slug, "deep-drill-3");
        assert!(is_valid_server_slug(&manual_dup.slug));

        state.set_existing_bots(vec![picker_bot("b-arch", "coding-lead", "코딩", "archived")]);
        state.apply_preset(1);
        assert_eq!(state.name_composer.text(), "코딩");
        let after_archived = state.build_request().expect("after archived");
        assert_eq!(after_archived.display_name, "코딩");
        assert_eq!(after_archived.slug, "coding-lead-2");

        let pr_tpl = BOT_TEMPLATES
            .iter()
            .find(|t| t.id == "pr_review")
            .expect("pr_review template");
        state.set_existing_bots(vec![picker_bot("b-pr", "pr-review", pr_tpl.title, "active")]);
        state.apply_template(pr_tpl);
        assert_eq!(state.name_composer.text(), format!("{} 2", pr_tpl.title));
        let tpl_second = state.build_request().expect("second template bot");
        assert_eq!(tpl_second.display_name, format!("{} 2", pr_tpl.title));
        assert_eq!(tpl_second.slug, "pr-review-2");
    }
}
