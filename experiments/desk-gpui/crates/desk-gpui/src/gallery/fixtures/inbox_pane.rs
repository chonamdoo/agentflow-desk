use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::BotApprovalCard;
use gpui::{AppContext, IntoElement, ParentElement, Styled, div};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::inbox_pane::{InboxItemView, InboxPane, WorkRequestPlace};
use crate::session_question_card::SessionQuestionMeta;

const SOURCES: &[&str] = &["inbox_pane.rs"];
const LONG_TITLE: &str = "긴승인제목-외부저장소동기화및워크플로우승인요청검토안내-20261208";
const LONG_BODY: &str = "https://ci.internal.example.com/approvals/20261208/long-approval-diff-summary-and-security-audit-details";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(InboxPane, SOURCES;
    "typical", Typical, typical, || sv(&["결정 1건이 기다립니다", "파일 수정 승인"]), None;
    "empty", Empty, empty, || sv(&["확인이 필요한 항목이 없습니다", "승인 요청이나 에이전트 알림이 도착하면 여기에 표시됩니다."]), None;
    "dense", Dense, dense, || sv(&["결정 4건이 기다립니다", "병합 검토", "스펙 승인", "코딩"]), None;
    "work-requests", Dense, work_requests, || sv(&["작업에서 확인할 일", "신청 표에 마감일 칸을 추가할까요?", "답변하기", "독서 모임 · 모집 문구", "파일 수정 승인"]), None;
    "blocked", Blocked, blocked, || sv(&["결정 1건이 기다립니다", "서버 연결이 일시적으로 중단되었습니다."]), None;
    "long-text", LongText, long_text, || sv(&["결정 1건이 기다립니다", LONG_TITLE]), None;
);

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
        "payloadSha256": "a".repeat(64),
        "policyEpoch": 1,
        "source": "needs_you_run"
    }))
    .unwrap()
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

fn work_question(id: &str, title: &str) -> SessionQuestionMeta {
    SessionQuestionMeta {
        inbox_id: id.to_string(),
        session_id: "sess-1".to_string(),
        request_id: format!("req-{id}"),
        item_id: id.to_string(),
        title: title.to_string(),
        body: String::new(),
        questions: serde_json::from_value(serde_json::json!([{
            "id": "q-1", "question": title,
            "options": [{"id": "yes", "label": "추가하기"}, {"id": "no", "label": "그대로 두기"}]
        }]))
        .unwrap(),
    }
}

fn work_requests(fx: &mut FixtureCx) -> GalleryView {
    let asked = [
        (
            "wreq-1",
            "question",
            "신청 표에 마감일 칸을 추가할까요?",
            "신청 화면에 모집 기간과 남은 자리 표시",
        ),
        (
            "wreq-2",
            "approval",
            "모집 문구를 확인해 주세요",
            "모집 문구",
        ),
        ("wreq-3", "approval", LONG_TITLE, LONG_BODY),
    ];
    build_pane(fx, move |pane| {
        let mut items: Vec<_> = asked
            .iter()
            .map(|(id, kind, title, _)| sample_item(id, kind, "high", title, ""))
            .collect();
        items.push(sample_item(
            "inbox-1",
            "approval",
            "high",
            "파일 수정 승인",
            "테스트 실행 후 변경 사항을 적용할까요?",
        ));
        pane.set_items(items);
        let (question, _, title, _) = asked[0];
        pane.set_question_metas(HashMap::from([(
            question.to_string(),
            work_question(question, title),
        )]));
        pane.set_work_places(
            asked
                .iter()
                .map(|(id, _, _, task)| {
                    let place = WorkRequestPlace {
                        project: "독서 모임".to_string(),
                        task: (*task).to_string(),
                        asked_ms: None,
                    };
                    ((*id).to_string(), place)
                })
                .collect(),
        );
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
