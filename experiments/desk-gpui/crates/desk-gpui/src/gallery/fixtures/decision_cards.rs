use std::sync::Arc;

use desk_protocol::decision_evidence::{
    EVIDENCE_OUTPUT_DISPLAY_LINES, EVIDENCE_REJECTED_TEXT, MAX_CLAIM_TEXT_CHARS,
    MAX_EVIDENCE_PATH_CHARS, MAX_EVIDENCE_URL_CHARS, MAX_RECOMMENDATION_REASON_CHARS,
    MAX_UNVERIFIED_ITEMS, TRIANGULATION_BUTTON_LABEL,
};
use desk_protocol::{A2UiCardView, GenUiBlock, RoomOwnerCard};
use gpui::{
    AnyElement, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
    div, px,
};

use crate::evidence_decision_card::{
    BlockProvenance, EVIDENCE_PROVENANCE_NOTICE_HOST_KO, EVIDENCE_PROVENANCE_NOTICE_KO,
    RECOMMENDATION_BADGE_KO, ROOM_MISSING_EVIDENCE_NOTICE_KO, SECTION_CONS_KO, SECTION_IMPACT_KO,
    SECTION_PROS_KO, TRIANGULATION_CHECK_FAILED_CHIP_KO, TRIANGULATION_DIFF_CHIP_KO,
    TRIANGULATION_SOURCE_PARAPHRASE_KO, TRIANGULATION_SOURCE_PROPOSER_KO,
    TRIANGULATION_SPLIT_BADGE_KO, UNVERIFIED_HEADING_KO,
};
use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::genui_view::{
    GenUiCallbacks, GenUiRenderContext, RoomActionProposalRenderCtx, render_genui_block,
    render_room_action_proposal_card, render_room_action_proposal_card_with_triangulate,
    stored_inline_block,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &[
    "genui_view.rs",
    "a2ui_card_view.rs",
    "evidence_decision_card.rs",
];
const TYPICAL_OPTS: &str = r#"[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"구현 시작","description":"전용 결정 카드 모듈을 추가합니다.","impact":[{"text":"GPUI 결정 카드 렌더링이 신규 모듈 한 곳에 모입니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1,"lineEnd":120,"note":"신규 모듈"}]}],"pros":[{"text":"린트와 토큰 검사가 0 위반을 유지합니다.","evidence":[{"kind":"command_output","command":"sh tools/lint-diff.sh --staged","output":"0 violations\nchecked files: 4"}]},{"text":"근거 저장 크기 상한 안에서 처리됩니다.","evidence":[{"kind":"measured_value","metric":"MAX_EVIDENCE_JSON_BYTES","value":"16 KiB"}]}],"cons":[{"text":"스펙 문서를 함께 대조하며 검수해야 합니다.","evidence":[{"kind":"link","url":"https://example.com/specs/dc","title":"결정 카드 규격"}]}]},{"optionId":"opt-2","actionKind":"save_research_artifact","label":"문서 저장","impact":[{"text":"조사 문서만 저장소에 기록합니다.","evidence":[{"kind":"file_line","path":"design/SPEC/notes/evidence-decision-cards.md","line":617,"lineEnd":700}]}],"pros":[{"text":"리뷰 면적이 가장 작습니다.","evidence":[{"kind":"measured_value","metric":"changed_rust_files","value":"0"}]}],"cons":[{"text":"화면에서 근거 카드를 바로 볼 수 없습니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs","line":2452}]}]}]"#;
const TYPICAL_EV: &str = r#"{"recommendation":{"optionId":"opt-1","reason":"신규 클린 모듈 분리로 기준선과 호환성을 지키며 기능을 열 수 있습니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]},"unverified":[{"text":"모바일 앱 화면 반영 일정은 미정입니다.","optionId":"opt-1","field":"impact","origin":"agent"},{"text":"후속 링크 클릭 동작은 다음 단계에서 연결합니다.","optionId":"opt-2","field":"cons","origin":"host","code":"no_evidence"}]}"#;
const BLOCKED_OPTS: &str = r#"[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"구현"},{"optionId":"opt-2","actionKind":"save_research_artifact","label":"저장"}]"#;
const BLOCKED_EV: &str = r#"{"unverified":[{"text":"경로 형식이 잘못된 주장","optionId":"opt-1","field":"impact","origin":"host","code":"invalid_evidence"},{"text":"존재하지 않는 옵션 추천 사유","field":"recommendation","origin":"host","code":"option_mismatch"},{"text":"근거 없이 제시된 장점","optionId":"opt-2","field":"pros","origin":"host","code":"no_evidence"}]}"#;
const CHOICE_LEGACY: &str = r#"{"blockId":"blk-cl","kind":"choice_list","title":"배포 시점 선택","subtitle":"근거 필드가 없는 기존 선택 블록입니다.","content":{"options":[{"id":"now","title":"지금 배포","subtitle":"검증 완료 후 진행","selected":true},{"id":"later","title":"오후에 배포","subtitle":"추가 검토 후 진행"}]}}"#;
const CHOICE_TYPICAL: &str = r#"{"blockId":"blk-ct","kind":"choice_list","title":"렌더링 모듈 배치 선택","content":{"options":[{"id":"mod-clean","title":"전용 클린 모듈 분리","subtitle":"evidence_decision_card.rs 신규 작성","selected":true,"impact":[{"text":"신규 모듈과 최소 호출부만 수정합니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]}],"pros":[{"text":"토큰 기준선 증가 없이 통과합니다.","evidence":[{"kind":"command_output","command":"sh tools/lint-diff.sh --staged","output":"0 violations"},{"kind":"measured_value","metric":"direct_design_values","value":"0"}]}],"cons":[{"text":"문서 규격과 토큰 표를 맞춰야 합니다.","evidence":[{"kind":"link","url":"https://example.com/docs/tokens","title":"토큰 표"}]}]},{"id":"inline","title":"기존 파일 내부 작성"}],"recommendation":{"optionId":"mod-clean","reason":"신규 파일이 토큰 0 위반을 보장합니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/design-token-baseline.json","line":26}]},"unverified":[{"text":"스크롤 성능은 추후 실측 예정입니다.","optionId":"mod-clean","field":"impact","origin":"agent"}]}}"#;
const FORM_EVIDENCE: &str = r#"{"blockId":"blk-fe","kind":"form","title":"새 작업 브랜치 정보 입력","submitLabel":"브랜치 설정 보내기","content":{"fields":[{"id":"branch","label":"브랜치 이름","placeholder":"feat/dc","required":true},{"id":"limit","label":"최대 라운드","type":"integer","value":"3"}],"impact":[{"text":"지정한 이름의 새 작업 브랜치를 준비합니다.","evidence":[{"kind":"file_line","path":"design/SPEC/CONTRACTS.md","line":1427,"lineEnd":1465}]}],"pros":[{"text":"기존 작업 트리를 건드리지 않습니다.","evidence":[{"kind":"measured_value","metric":"dirty_files","value":"0"}]}],"unverified":[{"text":"원격 브랜치 중복 여부는 실행 시 점검합니다.","field":"impact","origin":"agent"}]}}"#;
const CHOICE_BLOCKED: &str = r#"{"kind":"choice_list","title":"호스트 전용 키가 섞인 인라인 선택 블록","options":[{"id":"a","title":"안 A","pros":[{"text":"제외 대상","evidence":[{"kind":"measured_value","metric":"ms","value":"5"}]}]},{"id":"b","title":"안 B"}],"unverified":[{"text":"호스트 판정 모방","origin":"host"}]}"#;
const TRI_AGREE_EV: &str = r#"{"recommendation":{"optionId":"opt-1","reason":"신규 모듈 분리로 호환성을 지키며 안전하게 진행할 수 있습니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]},"triangulation":{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1","reason":"근거 파일과 린트 기준이 일치합니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1"]},{"source":"provider:codex","optionId":"opt-1","reason":"변경 범위가 좁고 기존 호출부를 깨지 않습니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1"]}],"evidenceCheck":{"verified":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1","file:design/SPEC/notes/evidence-decision-cards.md:617-700"],"failed":[]}}}"#;
const TRI_SPLIT_EV: &str = r#"{"recommendation":{"optionId":"opt-1","reason":"구현을 바로 시작하는 편이 빠릅니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]},"triangulation":{"mode":"manual","independence":"same_provider","outcome":"split","votes":[{"source":"proposer","optionId":"opt-1","reason":"신규 모듈 분리가 기준선을 유지합니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1","file:experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs:2452"]},{"source":"paraphrase","optionId":"opt-2","reason":"문서 저장 후 추가 검토가 안전합니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1","file:design/SPEC/notes/evidence-decision-cards.md:617-700"]}],"evidenceCheck":{"verified":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1"],"failed":["file:experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs:2452 (line_out_of_range)"]}}}"#;
const TRI_ABSTAIN_EV: &str = r#"{"recommendation":{"optionId":"opt-1","reason":"근거 파일이 확보되어 구현을 시작할 수 있습니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]},"triangulation":{"mode":"auto","independence":"same_provider","outcome":"abstain","votes":[{"source":"proposer","optionId":"opt-1","reason":"1차 제안 근거가 갖춰졌습니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1"]}],"evidenceCheck":{"verified":["file:experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs:1"],"failed":[]}}}"#;
const TRI_OFF_EV: &str = r#"{"recommendation":{"optionId":"opt-1","reason":"삼각검증이 꺼진 상태에서도 추천 블록은 정상 표시됩니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]},"triangulation":{"mode":"off","independence":"cross_provider","outcome":"split","votes":[{"source":"proposer","optionId":"opt-1","reason":"숨겨져야 하는 투표"},{"source":"provider:codex","optionId":"opt-2","reason":"숨겨져야 하는 투표"}]}}"#;
const CHOICE_TRI_SPLIT: &str = r#"{"blockId":"blk-ct-split","kind":"choice_list","title":"모듈 배치 의견이 갈린 선택 블록","content":{"options":[{"id":"mod-clean","title":"전용 클린 모듈 분리","subtitle":"evidence_decision_card.rs 신규 작성","selected":true,"impact":[{"text":"신규 모듈과 최소 호출부만 수정합니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/crates/desk-gpui/src/evidence_decision_card.rs","line":1}]}]},{"id":"inline","title":"기존 파일 내부 작성","subtitle":"단일 파일 유지"}],"recommendation":{"optionId":"mod-clean","reason":"신규 파일이 토큰 0 위반을 보장합니다.","evidence":[{"kind":"file_line","path":"experiments/desk-gpui/design-token-baseline.json","line":26}]},"triangulation":{"mode":"auto","independence":"cross_provider","outcome":"split","votes":[{"source":"proposer","optionId":"mod-clean","reason":"토큰 기준선 증가를 막을 수 있습니다.","evidenceRefs":["file:experiments/desk-gpui/design-token-baseline.json:26"]},{"source":"provider:claude","optionId":"inline","reason":"파일 수를 늘리지 않고 호출부와 함께 볼 수 있습니다.","evidenceRefs":["file:experiments/desk-gpui/crates/desk-gpui/src/genui_view.rs:1240"]}],"evidenceCheck":{"verified":["file:experiments/desk-gpui/design-token-baseline.json:26"],"failed":[]}}}}"#;
const A2UI_CARD: &str = r#"<a2ui>
$/note = ""
$/ok = true
$/rate = 80
$/target = "web"
$/at = "2026-12-30"
header = Row([Icon("star", "sm"), Text("17종 전체 조합", "h2")])
media = Column([Image("https://example.com/cover.png", "표지"), Video("https://example.com/v.mp4", "영상"), AudioPlayer("https://example.com/a.mp3", "음성")])
inputs = Column([TextField("메모", $/note), CheckBox("포함", $/ok), Slider($/rate, 0, 100, 10, "비중"), ChoicePicker([{ id: "web", label: "웹" }, { id: "app", label: "앱" }], $/target), DateTimeInput($/at, true, false, "일자")])
root = Card(Column([header, Divider("horizontal"), List([ProgressBar(0.8, "진행률", 1)]), media, inputs, Button(Text("제출하기"), action=Event("form.submit", { note: $/note, ok: $/ok, rate: $/rate, target: $/target, at: $/at }))]))
</a2ui>"#;
const A2UI_LONG: &str = r#"<a2ui>
$/a = "x"
root = Card(Column([ChoicePicker([{ id: "x", label: "좁은 창에서도 글자가 찌그러지거나 옆으로 넘치지 않고 다음 줄로 이어지는지 보는 긴 문장이에요. 이 문장은 일부러 한 줄보다 길게 적었어요. 그래서 창이 넓어도 줄이 바뀌어요." }, { id: "y", label: "둘째" }], $/a), Row([Icon("search"), Text("짧은 글"), Text("좁은 창에서도 글자가 찌그러지거나 옆으로 넘치지 않고 다음 줄로 이어지는지 보는 긴 문장이에요. 이 문장은 일부러 한 줄보다 길게 적었어요. 그래서 창이 넓어도 줄이 바뀌어요.")]), Row([Column([Text("왼쪽 좁은 창에서도 글자가 찌그러지거나 옆으로 넘치지 않고 다음 줄로 이어지는지 보는 긴 문장이에요. 이 문장은 일부러 한 줄보다 길게 적었어요. 그래서 창이 넓어도 줄이 바뀌어요.")]), Column([Text("오른쪽")])]), Row([Button(Text("짧은 버튼"), action=Event("card.reply", { a: $/a })), Button(Text("좁은 창에서도 글자가 찌그러지거나 옆으로 넘치지 않고 다음 줄로 이어지는지 보는 긴 문장이에요. 이 문장은 일부러 한 줄보다 길게 적었어요. 그래서 창이 넓어도 줄이 바뀌어요."), action=Event("form.submit", { a: $/a }))])]))
</a2ui>"#;
const A2UI_REFUSED: &str = r#"<a2ui>
root = Card(Tabs(Text("a")))
</a2ui>"#;
const A2UI_EXTENDED: &str = r###"{"blockId":"blk-ext","botId":"b","status":"open","content":{"a2ui":[{"version":"1.0","createSurface":{"surfaceId":"ext","catalogId":"agentflow.a2ui.v1","root":"root","components":[{"id":"root","component":"Column","children":["c","m","b"]},{"id":"c","component":"Code","code":"fn main() {\n    run();\n}","language":"rust"},{"id":"m","component":"Markdown","text":"## 순서\n- 먼저 빌드"},{"id":"b","component":"Breakdown","totalLabel":"모두","unit":"시간","items":[{"label":"설계","amount":2},{"label":"검토","amount":1}]}]}}]}}"###;
const A2UI_UNKNOWN: &str = r#"<a2ui>
root = Card(Column([Text("요약"), FancyChart("응답 시간 42ms", action=Event("chart.open"))]))
</a2ui>"#;
const KO_PAT: &str = "좁은 화면과 넓은 화면 모두에서 긴 한국어 문장이 찌그러지거나 가로로 넘치지 않고 줄바꿈되는지 점검하는 문장입니다. ";

macro_rules! entries {
    ($scr:ident; $($st:literal, $cls:ident, $b:expr, $e:expr;)*) => {
        &[$(GalleryEntry {
            screen: ScreenId::$scr, state: $st, class: StateClass::$cls, build: $b,
            viewports: ViewportSet::DEFAULT, themes: ThemeSet::DEFAULT,
            sources: SOURCES, expect: Some($e), min_nodes: None,
        }),*]
    };
}

pub const ROOM_ENTRIES: &[GalleryEntry] = entries!(DecisionCardRoom;
    "legacy-empty", Empty, |fx| room_v(fx, "g-r-leg", card("c-leg", "다음 작업을 골라 주세요.", r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"문서 저장"},{"optionId":"opt-2","actionKind":"start_coding_new_branch","label":"코딩 시작"}]"#, None), false), || sv(&["다음 작업을 골라 주세요.", "시장조사 문서 저장"]);
    "missing-evidence", Empty, |fx| room_v(fx, "g-r-mis", card("c-mis", "근거 없이 올라온 신규 제안 카드입니다.", r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"문서 저장"}]"#, Some("{}")), false), || sv(&["근거 없이 올라온 신규 제안 카드입니다.", ROOM_MISSING_EVIDENCE_NOTICE_KO]);
    "typical", Typical, |fx| room_v(fx, "g-r-typ", card("c-typ", "조사 결과를 바탕으로 다음 단계를 선택해 주세요.", TYPICAL_OPTS, Some(TYPICAL_EV)), false), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, SECTION_IMPACT_KO, SECTION_PROS_KO, SECTION_CONS_KO, UNVERIFIED_HEADING_KO, "파일", "명령", "실측", "링크"]);
    "dense", Dense, room_dense, || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, UNVERIFIED_HEADING_KO, "외 5건"]);
    "long-text", LongText, room_long, || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, "파일", "명령", "링크", UNVERIFIED_HEADING_KO]);
    "blocked", Blocked, |fx| room_v(fx, "g-r-blk", card("c-blk", "유효한 근거가 없어 모든 주장이 [미확인]으로 분리된 카드입니다.", BLOCKED_OPTS, Some(BLOCKED_EV)), false), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, UNVERIFIED_HEADING_KO, "경로 형식이 잘못된 주장 (근거 형식 오류)", "존재하지 않는 옵션 추천 사유 (추천 대상 옵션 없음)"]);
    "busy", Busy, |fx| room_v(fx, "g-r-busy", card("c-busy", "조사 결과를 바탕으로 다음 단계를 선택해 주세요.", TYPICAL_OPTS, Some(TYPICAL_EV)), true), || sv(&["실행 요청 중…", EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, UNVERIFIED_HEADING_KO]);
    "tri-agree-cross", Typical, |fx| room_v(fx, "g-r-tri-ag", card("c-tri-ag", "다른 프로바이더 교차 확인에서 합의된 제안 카드입니다.", TYPICAL_OPTS, Some(TRI_AGREE_EV)), false), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, "합의", "다른 프로바이더 교차 확인", TRIANGULATION_SOURCE_PROPOSER_KO, "codex 확인", "파일 확인 2건"]);
    "tri-split-same", Dense, |fx| room_v(fx, "g-r-tri-sp", card("c-tri-sp", "같은 프로바이더 재질의에서 의견이 갈린 제안 카드입니다.", TYPICAL_OPTS, Some(TRI_SPLIT_EV)), false), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, "갈림", "같은 프로바이더 확인", TRIANGULATION_SPLIT_BADGE_KO, TRIANGULATION_SOURCE_PROPOSER_KO, TRIANGULATION_SOURCE_PARAPHRASE_KO, TRIANGULATION_DIFF_CHIP_KO, "파일 확인 1건 · 파일 불일치 1건", TRIANGULATION_CHECK_FAILED_CHIP_KO]);
    "tri-abstain", Blocked, |fx| room_tri_v(fx, "g-r-tri-ab", card("c-tri-ab", "교차 확인이 실패해 수동 재시도 버튼이 열린 카드입니다.", TYPICAL_OPTS, Some(TRI_ABSTAIN_EV))), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, "교차 확인 실패", "같은 프로바이더 확인", TRIANGULATION_SOURCE_PROPOSER_KO, TRIANGULATION_BUTTON_LABEL]);
    "tri-off-hidden", Empty, |fx| room_v(fx, "g-r-tri-off", card("c-tri-off", "삼각검증이 꺼져 있어 결과 섹션이 숨겨진 카드입니다.", TYPICAL_OPTS, Some(TRI_OFF_EV)), false), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO]);
    "tri-long-cjk", LongText, room_tri_long, || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, "갈림", "다른 프로바이더 교차 확인", TRIANGULATION_SPLIT_BADGE_KO, TRIANGULATION_DIFF_CHIP_KO, TRIANGULATION_CHECK_FAILED_CHIP_KO]);
);

pub const CHOICE_ENTRIES: &[GalleryEntry] = entries!(DecisionCardChoice;
    "legacy-empty", Empty, |fx| genui_host_v(fx, "g-c-leg", serde_json::from_str(CHOICE_LEGACY).expect("cl")), || sv(&["배포 시점 선택", "지금 배포"]);
    "typical", Typical, |fx| genui_host_v(fx, "g-c-typ", serde_json::from_str(CHOICE_TYPICAL).expect("ct")), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, SECTION_IMPACT_KO, SECTION_PROS_KO, SECTION_CONS_KO, UNVERIFIED_HEADING_KO]);
    "form-evidence", Dense, |fx| genui_host_v(fx, "g-f-ev", serde_json::from_str(FORM_EVIDENCE).expect("fe")), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, SECTION_IMPACT_KO, SECTION_PROS_KO, UNVERIFIED_HEADING_KO]);
    "long-text", LongText, choice_long, || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, "파일", "명령", "링크", UNVERIFIED_HEADING_KO]);
    "blocked", Blocked, |fx| genui_v(fx, "g-c-blk", stored_inline_block("blk-cb", CHOICE_BLOCKED).expect("cb").with_agent_input_evidence_normalized()), || vec![EVIDENCE_PROVENANCE_NOTICE_KO.into(), UNVERIFIED_HEADING_KO.into(), format!("{EVIDENCE_REJECTED_TEXT} (근거 구조 오류로 전체 제외)")];
    "conversation-quote", Dense, conversation_quote_choice, || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, SECTION_IMPACT_KO, "대화", UNVERIFIED_HEADING_KO, "대화에 없는 주장 (대화에 없음)"]);
    "tri-split-choice", Typical, |fx| genui_host_v(fx, "g-c-tri-sp", serde_json::from_str(CHOICE_TRI_SPLIT).expect("cts")), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, "갈림", "다른 프로바이더 교차 확인", TRIANGULATION_SPLIT_BADGE_KO, TRIANGULATION_SOURCE_PROPOSER_KO, "claude 확인", TRIANGULATION_DIFF_CHIP_KO]);
    "a2ui-card", Dense, |fx| a2ui_v(fx, "g-c-a2ui", A2UI_CARD), || sv(&["17종 전체 조합", "그림 1개, 영상 1개, 음성 1개와 설명 보기", "메모", "비중", "1/2"]);
    "a2ui-long", LongText, |fx| a2ui_v(fx, "g-c-a2ui-long", A2UI_LONG), || sv(&["짧은 글", "오른쪽", "짧은 버튼"]);
    "a2ui-extended", Dense, |fx| genui_host_v(fx, "g-c-a2ui-ext", serde_json::from_str(A2UI_EXTENDED).expect("ext")), || sv(&["rust", "순서", "설계", "2 시간", "모두"]);
    "a2ui-refused", Blocked, |fx| a2ui_v(fx, "g-c-a2ui-no", A2UI_REFUSED), || sv(&[desk_protocol::A2UI_REFUSAL_LINE]);
    "a2ui-text-only", Blocked, |fx| a2ui_v(fx, "g-c-a2ui-txt", A2UI_UNKNOWN), || sv(&["응답 시간 42ms"]);
    "tri-manual-btn", Busy, |fx| genui_tri_v(fx, "g-c-tri-btn", serde_json::from_str(CHOICE_TYPICAL).expect("ctb")), || sv(&[EVIDENCE_PROVENANCE_NOTICE_HOST_KO, RECOMMENDATION_BADGE_KO, TRIANGULATION_BUTTON_LABEL]);
);

fn sv(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| (*s).to_string()).collect()
}

fn jstr(s: &str) -> String {
    serde_json::to_string(s).expect("json str")
}

fn wrap(id: &'static str, child: gpui::Div) -> AnyElement {
    div()
        .id(id)
        .block()
        .size_full()
        .overflow_y_scroll()
        .p(px(space::S4U))
        .child(child)
        .into_any_element()
}

fn card(id: &str, prompt: &str, opts: &str, ev: Option<&str>) -> RoomOwnerCard {
    let ev_lit = ev.map(jstr).unwrap_or_else(|| "null".into());
    let (ji, jp, jo) = (jstr(id), jstr(prompt), jstr(opts));
    let raw = format!(
        r#"{{"cardId":{ji},"kind":"action_proposal","roomId":"room-gallery","chainId":"chain-gallery","reason":"gallery","botId":"bot-pm","prompt":{jp},"status":"pending","optionsJson":{jo},"evidenceJson":{ev_lit},"seqOrder":1}}"#
    );
    serde_json::from_str(&raw).expect("room card")
}

fn room_v(fx: &mut FixtureCx, id: &'static str, c: RoomOwnerCard, in_flight: bool) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let ctx = RoomActionProposalRenderCtx {
            card_ix: 0,
            bot_name: "기획 봇",
            now_ms: 1_750_000_000_000,
            in_flight,
            enabled: true,
            palette,
            on_select: None,
        };
        wrap(id, render_room_action_proposal_card(&c, &ctx))
    })
}

fn genui_v(fx: &mut FixtureCx, id: &'static str, block: GenUiBlock) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let cb = GenUiCallbacks::default();
        let ctx = GenUiRenderContext::new("설계 봇", palette, &cb);
        wrap(id, render_genui_block(&block, &ctx))
    })
}

fn genui_host_v(fx: &mut FixtureCx, id: &'static str, block: GenUiBlock) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let cb = GenUiCallbacks::default();
        let mut ctx = GenUiRenderContext::new("설계 봇", palette, &cb);
        ctx.provenance = BlockProvenance::HostStored;
        wrap(id, render_genui_block(&block, &ctx))
    })
}

fn a2ui_v(fx: &mut FixtureCx, id: &'static str, source: &str) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let block = GenUiBlock {
        block_id: id.to_string(),
        status: "open".to_string(),
        card: Some(A2UiCardView::from_source(source)),
        ..GenUiBlock::default()
    };
    Box::new(move || {
        let cb = GenUiCallbacks {
            on_select_choice: Some(Arc::new(|_, _| {})),
            ..GenUiCallbacks::default()
        };
        let ctx = GenUiRenderContext::new("Nara", palette, &cb);
        wrap(id, render_genui_block(&block, &ctx))
    })
}

fn room_tri_v(fx: &mut FixtureCx, id: &'static str, c: RoomOwnerCard) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let ctx = RoomActionProposalRenderCtx {
            card_ix: 1,
            bot_name: "기획 봇",
            now_ms: 1_750_000_000_000,
            in_flight: false,
            enabled: true,
            palette,
            on_select: None,
        };
        let on_tri = Arc::new(|_: String, _: String| {});
        wrap(
            id,
            render_room_action_proposal_card_with_triangulate(&c, &ctx, Some(on_tri), false),
        )
    })
}

fn genui_tri_v(fx: &mut FixtureCx, id: &'static str, block: GenUiBlock) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        let cb = GenUiCallbacks::default();
        let mut ctx = GenUiRenderContext::new("설계 봇", palette, &cb);
        ctx.provenance = BlockProvenance::HostStored;
        ctx.on_triangulate = Some(Arc::new(|_: String| {}));
        wrap(id, render_genui_block(&block, &ctx))
    })
}

fn room_tri_long(fx: &mut FixtureCx) -> GalleryView {
    let p = long_path();
    let p2 = fill(
        "experiments/desk-gpui/crates/desk-gpui/src/",
        "alt_very_long_seg_",
        ".rs",
        MAX_EVIDENCE_PATH_CHARS,
    );
    let (r1, r2, rr, v1, v2) = (
        jstr(&format!("file:{p}:120-240")),
        jstr(&format!("file:{p2}:99 (line_out_of_range)")),
        jstr(&long_ko(MAX_RECOMMENDATION_REASON_CHARS)),
        jstr(&long_ko(MAX_CLAIM_TEXT_CHARS)),
        jstr(&long_ko(MAX_CLAIM_TEXT_CHARS)),
    );
    let ev = format!(
        r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"file_line","path":{},"line":120}}]}},"triangulation":{{"mode":"auto","independence":"cross_provider","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","reason":{v1},"evidenceRefs":[{r1}]}},{{"source":"provider:very_long_provider_slug_name_0123456789","optionId":"opt-2","reason":{v2},"evidenceRefs":[{r2}]}}],"evidenceCheck":{{"verified":[{r1}],"failed":[{r2}]}}}}}}"#,
        jstr(&p),
    );
    room_v(
        fx,
        "g-r-tri-long",
        card("c-tri-long", &long_ko(120), TYPICAL_OPTS, Some(&ev)),
        false,
    )
}

fn fill(pre: &str, pat: &str, suf: &str, limit: usize) -> String {
    let n = limit - pre.len() - suf.len();
    let mid: String = pat.chars().cycle().take(n).collect();
    format!("{pre}{mid}{suf}")
}

fn long_ko(n: usize) -> String {
    fill("", KO_PAT, "", n)
}

fn long_path() -> String {
    let base = "experiments/desk-gpui/crates/desk-gpui/src/";
    fill(base, "very_long_segment_", ".rs", MAX_EVIDENCE_PATH_CHARS)
}

fn long_claims_fields(p: &str) -> String {
    let (t, jp, n100, n90) = (
        jstr(&long_ko(MAX_CLAIM_TEXT_CHARS)),
        jstr(p),
        jstr(&long_ko(100)),
        jstr(&long_ko(90)),
    );
    let out: String = (1..=(EVIDENCE_OUTPUT_DISPLAY_LINES + 4))
        .map(|i| format!("line-{i:02}: evidence_decision_card_output_excerpt"))
        .collect::<Vec<_>>()
        .join("\n");
    let cmd = jstr(&format!("cargo test --locked {}", "filter_".repeat(8)));
    let jout = jstr(&out);
    let url = jstr(&fill(
        "https://example.com/evidence/",
        "abcdefghij0123456789",
        "",
        MAX_EVIDENCE_URL_CHARS,
    ));
    format!(
        r#""impact":[{{"text":{t},"evidence":[{{"kind":"file_line","path":{jp},"line":120,"lineEnd":240,"note":{n100}}}]}}],"pros":[{{"text":{t},"evidence":[{{"kind":"command_output","command":{cmd},"output":{jout}}}]}}],"cons":[{{"text":{t},"evidence":[{{"kind":"link","url":{url},"title":{n90}}}]}}]"#
    )
}

fn room_dense(fx: &mut FixtureCx) -> GalleryView {
    let kinds = "save_research_artifact generate_wireframe_preview start_coding_new_branch create_new_project continue_with_bot dismiss";
    let opts: Vec<String> = kinds.split_whitespace().enumerate().map(|(i, k)| {
        let n = i + 1;
        if k == "dismiss" {
            return format!(r#"{{"optionId":"opt-{n}","actionKind":"{k}","label":"닫기"}}"#);
        }
        let mk = |p: &str| (1..=3).map(|c| format!(r#"{{"text":"옵션 {n} {p} {c}번","evidence":[{{"kind":"file_line","path":"src/m_{n}.rs","line":{},"lineEnd":{}}},{{"kind":"measured_value","metric":"m_{n}_{c}","value":"{c} ms"}}]}}"#, c * 10, c * 10 + 5)).collect::<Vec<_>>().join(",");
        format!(r#"{{"optionId":"opt-{n}","actionKind":"{k}","label":"옵션 {n}","impact":[{}],"pros":[{}],"cons":[{}]}}"#, mk("영향"), mk("장점"), mk("단점"))
    }).collect();
    let unv: Vec<String> = (1..=MAX_UNVERIFIED_ITEMS).map(|n| {
        let (orig, code) = if n <= 4 { ("agent", "") } else { ("host", r#","code":"no_evidence""#) };
        format!(r#"{{"text":"미확인 항목 {n}번: 추가 실측이 필요합니다.","optionId":"opt-{}","field":"{}","origin":"{orig}"{code}}}"#, ((n - 1) % 5) + 1, ["impact", "pros", "cons"][n % 3])
    }).collect();
    let ev = format!(
        r#"{{"recommendation":{{"optionId":"opt-3","reason":"모든 상한 조건에서 3개 근거를 함께 보여 줍니다.","evidence":[{{"kind":"file_line","path":"src/evidence_decision_card.rs","line":10}},{{"kind":"measured_value","metric":"MAX_UNVERIFIED_ITEMS","value":"24"}},{{"kind":"link","url":"https://example.com/limits","title":"상한 표"}}]}},"unverified":[{}],"unverifiedOverflow":5}}"#,
        unv.join(",")
    );
    let c = card(
        "c-dense",
        "최대 상한(6개 옵션, 항목별 9개 주장, 미확인 24건 + 초과 5건) 밀도 검증 카드입니다.",
        &format!("[{}]", opts.join(",")),
        Some(&ev),
    );
    room_v(fx, "g-r-dense", c, false)
}

fn room_long(fx: &mut FixtureCx) -> GalleryView {
    let p = long_path();
    let opts = format!(
        r#"[{{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"긴 텍스트",{}}}]"#,
        long_claims_fields(&p)
    );
    let (rr, uc) = (
        jstr(&long_ko(MAX_RECOMMENDATION_REASON_CHARS)),
        jstr(&long_ko(MAX_CLAIM_TEXT_CHARS)),
    );
    let ev = format!(
        r#"{{"recommendation":{{"optionId":"opt-1","reason":{rr},"evidence":[{{"kind":"measured_value","metric":"long_measured_metric_identifier","value":"99.95%"}}]}},"unverified":[{{"text":{uc},"optionId":"opt-1","field":"impact","origin":"agent"}}]}}"#
    );
    room_v(
        fx,
        "g-r-long",
        card("c-long", &long_ko(120), &opts, Some(&ev)),
        false,
    )
}

fn conversation_quote_choice(fx: &mut FixtureCx) -> GalleryView {
    let (q80, q81, note) = (jstr(&long_ko(80)), jstr(&long_ko(81)), jstr("소유자 제약"));
    let raw = format!(
        r#"{{"blockId":"blk-cq","kind":"choice_list","title":"대화 인용 근거 선택","content":{{"options":[{{"id":"opt-a","title":"안 A","impact":[{{"text":"사용자가 말한 제약을 지킵니다.","evidence":[{{"kind":"conversation_ref","messageId":"m1","quote":{q80}}}]}},{{"text":"긴 인용은 앞 79자만 보입니다.","evidence":[{{"kind":"conversation_ref","quote":{q81},"note":{note}}}]}},{{"text":"삭제된 인용도 칩으로 보입니다.","evidence":[{{"kind":"conversation_ref","quote":"[삭제된 인용]"}}]}}]}},{{"id":"opt-b","title":"안 B"}}],"unverified":[{{"text":"대화에 없는 주장","optionId":"opt-a","field":"impact","origin":"host","code":"quote_not_found"}}]}}}}"#
    );
    genui_host_v(fx, "g-c-cq", serde_json::from_str(&raw).expect("cq"))
}

fn choice_long(fx: &mut FixtureCx) -> GalleryView {
    let p = long_path();
    let (jt, jo, js, jp, rr, uc) = (
        jstr(&long_ko(90)),
        jstr(&long_ko(96)),
        jstr(&long_ko(80)),
        jstr(&p),
        jstr(&long_ko(MAX_RECOMMENDATION_REASON_CHARS)),
        jstr(&long_ko(MAX_CLAIM_TEXT_CHARS)),
    );
    let cf = long_claims_fields(&p);
    let raw = format!(
        r#"{{"blockId":"blk-clong","kind":"choice_list","title":{jt},"content":{{"options":[{{"id":"opt-long","title":{jo},"subtitle":{js},{cf}}}],"recommendation":{{"optionId":"opt-long","reason":{rr},"evidence":[{{"kind":"file_line","path":{jp},"line":42}}]}},"unverified":[{{"text":{uc},"optionId":"opt-long","field":"pros","origin":"agent"}}]}}}}"#
    );
    genui_host_v(fx, "g-c-long", serde_json::from_str(&raw).expect("clong"))
}
