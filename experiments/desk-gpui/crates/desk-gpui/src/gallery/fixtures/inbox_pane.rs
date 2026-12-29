use std::sync::Arc;

use desk_protocol::{BotApprovalCard, UserQuestionOption, UserQuestionPrompt};
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::sv;
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::inbox_pane::{InboxItemView, InboxPane};
use crate::session_question_card::SessionQuestionMeta;
use crate::ui_components::{stopped_run_cancel_label, stopped_run_notice};

const SOURCES: &[&str] = &["inbox_pane.rs", "inbox_connection.rs"];
const QUESTION_SOURCES: &[&str] = &[
    "inbox_pane.rs",
    "inbox_connection.rs",
    "session_question_card.rs",
];
const LONG_TITLE: &str = "긴승인제목-외부저장소동기화및워크플로우승인요청검토안내-20261208";
const LONG_BODY: &str = "https://ci.internal.example.com/approvals/20261208/long-approval-diff-summary-and-security-audit-details";

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| sv(&["결정 1건이 기다립니다", "파일 수정 승인"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "empty",
        class: StateClass::Empty,
        build: empty,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            sv(&[
                "확인이 필요한 항목이 없습니다",
                "승인 요청이나 에이전트 알림이 도착하면 여기에 표시됩니다.",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "dense",
        class: StateClass::Dense,
        build: dense,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| sv(&["결정 4건이 기다립니다", "병합 검토", "스펙 승인", "코딩"])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "blocked",
        class: StateClass::Blocked,
        build: blocked,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| {
            sv(&[
                "결정 1건이 기다립니다",
                "서버 연결이 일시적으로 중단되었습니다.",
            ])
        }),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "long-text",
        class: StateClass::LongText,
        build: long_text,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| sv(&["결정 1건이 기다립니다", LONG_TITLE])),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "stopped-run",
        class: StateClass::Typical,
        build: |fx| stopped_run(fx, false),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| stopped_run_expectations(false)),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "stopped-run-en",
        class: StateClass::Typical,
        build: |fx| stopped_run(fx, true),
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(|| stopped_run_expectations(true)),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "stopped-run-options",
        class: StateClass::Typical,
        build: stopped_run_with_options,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(stopped_run_options_expectations),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::InboxPane,
        state: "session-question",
        class: StateClass::Typical,
        build: session_question,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: QUESTION_SOURCES,
        expect: Some(|| sv(&["배포 방식 선택", "점진 배포"])),
        min_nodes: None,
    },
];

fn sample_item(id: &str, kind: &str, priority: &str, title: &str, body: &str) -> InboxItemView {
    InboxItemView {
        id: id.to_string(),
        kind: kind.to_string(),
        status: "open".to_string(),
        priority: priority.to_string(),
        title: title.to_string(),
        body: body.to_string(),
        project_id: Some("proj-1".to_string()),
        session_id: Some("sess-1".to_string()),
        request_id: Some(format!("req-{id}")),
        is_factory_paused: false,
    }
}

fn sample_bot_card() -> BotApprovalCard {
    serde_json::from_value(serde_json::json!({
        "cardId": "needs_you:run_1",
        "approvalId": "needs_you:run_1",
        "kind": "question",
        "botId": "bot-code",
        "botName": "코딩",
        "runId": "run_1",
        "descriptor": { "tool": "custom", "actionClass": "resume_run", "target": "run_1" },
        "payloadSha256": "a".repeat(64),
        "policyEpoch": 1,
        "source": "needs_you_run"
    }))
    .unwrap()
}

fn stopped_run_expectations(english: bool) -> Vec<String> {
    sv(&[
        stopped_run_notice(english),
        stopped_run_cancel_label(english),
        "!text:승인",
        "!text:거절",
        "!text:요청 사유",
    ])
}

fn stopped_run(fx: &mut FixtureCx, english: bool) -> GalleryView {
    build_pane(fx, move |pane| {
        pane.english = english;
        pane.set_bot_approvals(vec![sample_bot_card()]);
    })
}

fn stopped_run_options_expectations() -> Vec<String> {
    let mut expected = stopped_run_expectations(false);
    expected.extend(sv(&["!text:답변 보내기", "!text:오전 9시"]));
    expected
}

fn stopped_run_with_options(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        pane.set_bot_approvals(vec![BotApprovalCard {
            card_id: "apr:resume-1".to_string(),
            approval_id: "resume-1".to_string(),
            question_options: sv(&["오전 9시", "오후 2시"]),
            ..sample_bot_card()
        }]);
    })
}

fn build_pane(fx: &mut FixtureCx, configure: impl FnOnce(&mut InboxPane) + 'static) -> GalleryView {
    let theme = fx.theme;
    let entity = fx.app.new(|cx| {
        let mut pane = InboxPane::new(
            cx,
            Arc::new(|_, _| {}),
            Arc::new(|_| {}),
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
        );
        pane.theme_mode = theme;
        configure(&mut pane);
        pane
    });
    Box::new(move || div().size_full().child(entity.clone()).into_any_element())
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        pane.set_items(vec![sample_item(
            "inbox-1",
            "approval",
            "high",
            "파일 수정 승인",
            "테스트 실행 후 변경 사항을 적용할까요?",
        )]);
    })
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |_| {})
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        pane.set_items(vec![
            sample_item(
                "inbox-1",
                "pr_review",
                "urgent",
                "릴리즈 PR 병합 검토",
                "CI 4/4 통과",
            ),
            sample_item(
                "inbox-2",
                "spec_approval",
                "high",
                "API 스펙 승인",
                "신규 필드 2건 추가",
            ),
            sample_item(
                "inbox-3",
                "question",
                "normal",
                "배포 대상 환경 확인",
                "스테이징 반영 여부",
            ),
            sample_item(
                "inbox-4",
                "message",
                "low",
                "주간 리포트 생성 완료",
                "요약 파일 저장됨",
            ),
        ]);
        pane.set_bot_approvals(vec![sample_bot_card()]);
    })
}

fn blocked(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        pane.gate_blocked = true;
        pane.error_message = Some("서버 연결이 일시적으로 중단되었습니다.".to_string());
        pane.set_items(vec![sample_item(
            "inbox-blocked",
            "run_failed",
            "urgent",
            "실행 게이트 차단",
            "잠금 해제 후 재시도하세요.",
        )]);
    })
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        pane.set_items(vec![sample_item(
            "inbox-long",
            "approval",
            "high",
            LONG_TITLE,
            LONG_BODY,
        )]);
    })
}

fn session_question(fx: &mut FixtureCx) -> GalleryView {
    build_pane(fx, |pane| {
        let item = sample_item(
            "inbox-q1",
            "question",
            "high",
            "배포 방식 선택",
            "어떤 방식으로 배포할까요?",
        );
        pane.question_metas.insert(
            "inbox-q1".to_string(),
            SessionQuestionMeta {
                inbox_id: "inbox-q1".to_string(),
                session_id: "sess-1".to_string(),
                request_id: "req-inbox-q1".to_string(),
                item_id: "item-q1".to_string(),
                title: "배포 방식 선택".to_string(),
                body: "어떤 방식으로 배포할까요?".to_string(),
                questions: vec![UserQuestionPrompt {
                    id: "q-deploy".to_string(),
                    header: Some("배포".to_string()),
                    question: "어떤 방식으로 배포할까요?".to_string(),
                    options: vec![
                        UserQuestionOption {
                            id: "opt-canary".to_string(),
                            label: "점진 배포".to_string(),
                            description: Some("트래픽 10%부터 시작합니다.".to_string()),
                        },
                        UserQuestionOption {
                            id: "opt-all".to_string(),
                            label: "전체 배포".to_string(),
                            description: Some("모든 인스턴스에 바로 반영합니다.".to_string()),
                        },
                    ],
                    multi_select: false,
                    allow_free_text: true,
                }],
            },
        );
        pane.selected_item_id = Some("inbox-q1".to_string());
        pane.set_items(vec![item]);
    })
}
