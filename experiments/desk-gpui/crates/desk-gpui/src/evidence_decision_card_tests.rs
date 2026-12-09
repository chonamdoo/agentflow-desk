use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::decision_evidence::{
    EVIDENCE_OUTPUT_DISPLAY_LINES, TRIANGULATION_BUTTON_LABEL, TriangulationIndependence,
    TriangulationOutcome, contains_forbidden_triangulation_wording,
};
use desk_protocol::{
    CardEvidence, EvidenceItem, GenUiBlock, GenUiOption, OptionClaims, RoomActionKind,
    RoomActionProposalOption, RoomCardEvidenceState as S, RoomOwnerCard, UnverifiedItem,
};
use serde::de::DeserializeOwned;

use crate::evidence_decision_card::*;
use crate::genui_view::{
    GenUiCallbacks, GenUiRenderContext, GenUiTriangulateHandler, RoomActionProposalRenderCtx,
    RoomActionProposalTriangulateHandler, parse_inline_a2ui_block, render_genui_block,
    render_genui_block_default, render_room_action_proposal_card_with_triangulate,
};
use crate::theme::{DARK_PALETTE, LIGHT_PALETTE, ThemeMode, ThemePalette};

fn de<T: DeserializeOwned>(raw: &str) -> T {
    serde_json::from_str(raw).expect("json")
}

#[test]
fn formats_all_evidence_kinds_and_rejects_unsafe_urls() {
    let items: Vec<EvidenceItem> = de(r#"[
        {"kind":"file_line","path":"server-rs/src/a.rs","line":10,"lineEnd":20,"note":"메모"},
        {"kind":"file_line","path":"src/m.rs","line":5,"lineEnd":5},
        {"kind":"measured_value","metric":"MAX_BYTES","value":"64 KiB"},
        {"kind":"link","url":"https://example.com/docs","title":"설계 문서"},
        {"kind":"future_kind","note":"확장 메모"},
        {"kind":"future_bare"},
        {"kind":" file_line ","path":"src/a.rs","line":1}
    ]"#);
    let want = [
        ("파일", "server-rs/src/a.rs:10-20", None, Some("메모")),
        ("파일", "src/m.rs:5", None, None),
        ("실측", "MAX_BYTES = 64 KiB", None, None),
        ("링크", "https://example.com/docs", Some("설계 문서"), None),
        ("future_kind", "", None, Some("확장 메모")),
        ("future_bare", "", None, None),
        ("file_line", "", None, None),
    ];
    for (item, (k, p, t, n)) in items.iter().zip(want) {
        let c = format_evidence_item(item).expect("chip");
        assert_eq!(c.kind_label, k);
        assert_eq!(c.primary_line, p);
        assert_eq!(c.title_line.as_deref(), t);
        assert_eq!(c.note_line.as_deref(), n);
    }

    let cmd: EvidenceItem = de(
        r#"{"kind":"command_output","command":"sh tools/lint-diff.sh","output":"1\n2\n3\n4\n5\n6\n7\n8"}"#,
    );
    let c = format_evidence_item(&cmd).expect("cmd");
    assert_eq!(c.kind_label, "명령");
    assert_eq!(c.primary_line, "$ sh tools/lint-diff.sh");
    assert_eq!(c.output_lines.len(), EVIDENCE_OUTPUT_DISPLAY_LINES);
    assert_eq!(c.output_lines[5], "6…");

    let bad_list = "javascript:alert(1) JAVASCRIPT:void(0) data:text/html,<script> file:///etc/passwd ftp://example.com/f http://127.0.0.1:8080/s http://localhost/a https://u:p@example.com/ https://x.local/a https://x.internal/a https://x.ts.net/a https://10.0.0.1/a";
    for bad in bad_list.split_whitespace() {
        assert!(!is_safe_evidence_link_url(bad), "reject {bad}");
        let ev = EvidenceItem {
            kind: "link".into(),
            url: Some(bad.into()),
            ..Default::default()
        };
        assert!(format_evidence_item(&ev).is_none());
    }
    assert!(is_safe_evidence_link_url("https://example.com/spec"));
}

#[test]
fn q3_legacy_vs_empty_object_unverified_and_forbidden_wording() {
    let legacy: RoomOwnerCard = de(
        r#"{"cardId":"c1","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"l","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":null}"#,
    );
    let missing: RoomOwnerCard = de(
        r#"{"cardId":"c2","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"n","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{}"}"#,
    );
    let labels = HashMap::from([("opt-1".into(), "기존 프로젝트 새 브랜치로 코딩 시작".into())]);
    let rh = |c: &RoomOwnerCard, p| {
        render_room_evidence_header(c.evidence_state(), &c.parsed_evidence(), &labels, p)
    };
    assert_eq!(legacy.evidence_state(), S::Legacy);
    assert!(rh(&legacy, &DARK_PALETTE).is_none());
    assert_eq!(missing.evidence_state(), S::MissingEvidence);
    assert!(rh(&missing, &LIGHT_PALETTE).is_some());

    let ev_ok: CardEvidence = de(
        r#"{"recommendation":{"optionId":"opt-1","reason":"좁은 변경","evidence":[{"kind":"file_line","path":"src/m.rs","line":1}]}}"#,
    );
    let ev_no: CardEvidence =
        de(r#"{"recommendation":{"optionId":"opt-1","reason":"좁은 변경","evidence":[]}}"#);
    let rec = ev_ok.recommendation.as_ref().expect("rec");
    let rec_view = build_recommendation_view(rec, &labels).expect("r");
    assert_eq!(rec_view.option_label, "기존 프로젝트 새 브랜치로 코딩 시작");
    assert_eq!(
        valid_recommended_option_id(&ev_ok, &labels).as_deref(),
        Some("opt-1")
    );
    assert_eq!(valid_recommended_option_id(&ev_no, &labels), None);

    let dup: Vec<GenUiOption> = de(r#"[{"id":"a","title":"첫째"},{"id":"a","title":"둘째"}]"#);
    let dup_labels = build_genui_option_labels(&dup);
    assert_eq!(dup_labels.get("a").map(String::as_str), Some("첫째"));

    let mut copy: Vec<String> = [
        EVIDENCE_PROVENANCE_NOTICE_KO,
        EVIDENCE_PROVENANCE_NOTICE_HOST_KO,
        ROOM_MISSING_EVIDENCE_NOTICE_KO,
        SECTION_IMPACT_KO,
        SECTION_PROS_KO,
        SECTION_CONS_KO,
        RECOMMENDATION_BADGE_KO,
        UNVERIFIED_HEADING_KO,
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    copy.push(format_unverified_overflow(5).expect("ov"));
    let quote_chip = format_evidence_item(&EvidenceItem {
        kind: "conversation_ref".into(),
        quote: Some("무중단으로 해 주세요".into()),
        ..Default::default()
    })
    .expect("quote chip");
    copy.push(quote_chip.kind_label);
    let quote_row = format_unverified_row(
        &de(r#"{"text":"사용자 제약을 지킨다","origin":"host","code":"quote_not_found"}"#),
        &labels,
    )
    .expect("quote row");
    copy.push(quote_row.text);
    assert_eq!(format_unverified_overflow(0), None);
    let unv_items: Vec<UnverifiedItem> = de(r#"[
        {"text":"항목","optionId":"opt-1","field":"pros","origin":"host","code":"invalid_evidence"},
        {"text":"항목","field":"recommendation","origin":"host","code":"option_mismatch"},
        {"text":"항목","origin":"host","code":"evidence_rejected"},
        {"text":"항목","optionId":"opt-1","field":"impact","origin":"host","code":"no_evidence"}
    ]"#);
    let sufs = [
        "(근거 형식 오류)",
        "(추천 대상 옵션 없음)",
        "(근거 구조 오류로 전체 제외)",
        "항목",
    ];
    for (u, suf) in unv_items.iter().zip(sufs) {
        let row = format_unverified_row(u, &labels).expect("row");
        assert!(row.text.ends_with(suf));
        copy.extend(row.source_chip);
        copy.push(row.text);
    }
    for t in &copy {
        assert!(
            ["확신", "정답", "검증됨", "✓"]
                .iter()
                .all(|w| !t.contains(w)),
            "bad `{t}`"
        );
    }
    assert_eq!(
        sanitize_single_line_text("\u{202E}숨은\u{200B}텍스트\t줄\n끝\u{FEFF}"),
        "숨은텍스트 줄 끝"
    );
    let ll = HashMap::from([(
        "opt-l".into(),
        "아주긴한국어옵션이름이칩폭을넘지않고안전하게줄여지는지점검하는긴문장".into(),
    )]);
    let ul: UnverifiedItem =
        de(r#"{"text":"사유","optionId":"opt-l","field":"pros","origin":"agent"}"#);
    let lr = format_unverified_row(&ul, &ll).expect("lr");
    assert!(
        lr.source_chip
            .as_deref()
            .is_some_and(|c| c.contains("… · 장점"))
    );
}

#[test]
fn inline_a2ui_normalization_and_genui_choice_form_evidence_render() {
    let spoofed = r#"{"kind":"choice_list","title":"안 선택","options":[{"id":"a","title":"안 A","pros":[{"text":"빠름","evidence":[{"kind":"measured_value","metric":"ms","value":"12"}]}]}],"unverified":[{"text":"스푸핑","origin":"host"}]}"#;
    let parsed = parse_inline_a2ui_block("blk-s", spoofed).expect("p");
    assert!(parsed.options()[0].pros.is_empty());
    assert_eq!(
        parsed.decision_evidence().unverified[0].code.as_deref(),
        Some("evidence_rejected")
    );

    let unbacked = r#"{"kind":"choice_list","title":"안 선택","options":[{"id":"a","title":"안 A","impact":[{"text":"근거 없음"}],"pros":[{"text":"근거 있음","evidence":[{"kind":"file_line","path":"src/m.rs","line":10}]}]}]}"#;
    let moved = parse_inline_a2ui_block("blk-m", unbacked).expect("m");
    assert!(moved.options()[0].impact.is_empty() && moved.options()[0].pros.len() == 1);
    assert_eq!(
        moved.decision_evidence().unverified[0].code.as_deref(),
        Some("no_evidence")
    );

    let inline_form = r#"{"kind":"form","title":"입력","fields":[{"id":"n","label":"이름"}],"impact":[{"text":"변경","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}]}"#;
    let parsed_form = parse_inline_a2ui_block("blk-f", inline_form).expect("inline form");
    assert_eq!(parsed_form.kind, desk_protocol::GenUiKind::Form);
    assert_eq!(parsed_form.block_claims().impact.len(), 1);

    let form_block: GenUiBlock = de(
        r#"{"blockId":"blk-fe","kind":"form","title":"환경 입력","content":{"fields":[{"id":"b","label":"브랜치","required":true}],"impact":[{"text":"설정","evidence":[{"kind":"link","url":"https://example.com/g","title":"가이드"}]}],"unverified":[{"text":"권한 미점검","origin":"agent"}]}}"#,
    );
    let claims: OptionClaims = de(
        r#"{"impact":[{"text":"영향","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}],"pros":[{"text":"장점","evidence":[{"kind":"measured_value","metric":"m","value":"1"}]}],"cons":[{"text":"단점","evidence":[{"kind":"link","url":"https://example.com"}]}]}"#,
    );
    let cb = GenUiCallbacks::default();
    let (ee, el) = (CardEvidence::default(), HashMap::new());
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let pal = ThemePalette::for_mode(mode);
        let _ = render_genui_block_default(&moved, "설계 봇", pal, &cb);
        let _ = render_genui_block_default(&form_block, "설계 봇", pal, &cb);
        assert!(render_option_claims_section(&claims, pal).is_some());
        assert!(render_option_claims_section(&OptionClaims::default(), pal).is_none());
        assert!(
            render_unverified_section_with_heading(&ee, &el, pal, UNVERIFIED_HEADING_KO, 0)
                .is_none()
        );
        assert!(
            render_genui_evidence_header(
                &ee,
                false,
                EvidenceNotice::new(BlockProvenance::ClientParsed),
                &el,
                pal
            )
            .is_none()
        );
    }
}

#[test]
fn r2_hardening_form_rec_guard_corrupt_evidence_sanitized_ids_and_dismiss_parity() {
    let form_with_rec: GenUiBlock = de(
        r#"{"blockId":"blk-fr","kind":"form","title":"설정 입력","content":{"fields":[{"id":"b","label":"브랜치"}],"options":[{"id":"a","title":"안 A"}],"recommendation":{"optionId":"a","reason":"임의 추천","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}}"#,
    );
    assert!(form_with_rec.options().is_empty());
    let form_ev = form_with_rec.decision_evidence();
    assert!(form_ev.recommendation.is_none());
    assert_eq!(form_ev.unverified.len(), 1);
    assert_eq!(
        form_ev.unverified[0].code.as_deref(),
        Some("option_mismatch")
    );
    let raw_form_rec_ev: CardEvidence = de(
        r#"{"recommendation":{"optionId":"a","reason":"임의 추천","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}"#,
    );
    let form_claims = form_with_rec.block_claims();
    let form_ref = GenUiDecisionEvidenceRef {
        evidence: &raw_form_rec_ev,
        block_claims: &form_claims,
    };
    assert!(!genui_form_has_evidence(form_ref));
    let form_tri_ev: CardEvidence = de(
        r#"{"triangulation":{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[]}}"#,
    );
    assert!(!genui_form_has_evidence(GenUiDecisionEvidenceRef {
        evidence: &form_tri_ev,
        block_claims: &OptionClaims::default(),
    }));
    let rec_a = raw_form_rec_ev.recommendation.as_ref().expect("rec_a");
    assert!(build_recommendation_view(rec_a, &HashMap::new()).is_none());
    assert!(
        build_recommendation_view(rec_a, &HashMap::from([("other".into(), "다른 안".into())]))
            .is_none()
    );
    assert_eq!(
        valid_recommended_option_id(&raw_form_rec_ev, &HashMap::new()),
        None
    );

    let filtered_card: RoomOwnerCard = de(
        r#"{"cardId":"c-filt","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"f","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"},{\"optionId\":\"opt-2\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"코딩\"}]","evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-2\",\"reason\":\"코딩 추천\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":1}]}}"}"#,
    );
    let kept_opt: RoomActionProposalOption =
        de(r#"{"optionId":"opt-1","actionKind":"save_research_artifact","label":"저장"}"#);
    let filtered_ctx = RoomDecisionEvidenceContext::from_card(
        &filtered_card,
        &[(RoomActionKind::SaveResearchArtifact, kept_opt)],
    );
    assert_eq!(filtered_ctx.recommended_option_id(), None);
    let filt_rec = filtered_ctx.evidence.recommendation.as_ref().expect("fr");
    assert!(build_recommendation_view(filt_rec, &filtered_ctx.labels).is_none());

    for bad_ev in [
        r#""{broken""#,
        r#""not-json""#,
        r#""[]""#,
        r#""null""#,
        "123",
    ] {
        let raw = format!(
            r#"{{"cardId":"c-bad","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"b","optionsJson":"[]","evidenceJson":{bad_ev}}}"#
        );
        let c: RoomOwnerCard = de(&raw);
        let ctx = RoomDecisionEvidenceContext::from_card(&c, &[]);
        assert_eq!(ctx.state, S::Legacy, "corrupt {bad_ev} must be Legacy");
    }
    for ok_ev in [r#""{}""#, "{}"] {
        let raw = format!(
            r#"{{"cardId":"c-ok","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"b","optionsJson":"[]","evidenceJson":{ok_ev}}}"#
        );
        let c: RoomOwnerCard = de(&raw);
        let ctx = RoomDecisionEvidenceContext::from_card(&c, &[]);
        assert_eq!(
            ctx.state,
            S::MissingEvidence,
            "empty {ok_ev} must stay MissingEvidence"
        );
    }

    let padded_opts: Vec<GenUiOption> = de(r#"[{"id":" a ","title":"안 A"}]"#);
    let padded_labels = build_genui_option_labels(&padded_opts);
    assert_eq!(padded_labels.get("a").map(String::as_str), Some("안 A"));
    let padded_ev: CardEvidence = de(
        r#"{"recommendation":{"optionId":"a","reason":"패딩 매칭","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}"#,
    );
    assert_eq!(
        valid_recommended_option_id(&padded_ev, &padded_labels).as_deref(),
        Some("a")
    );
    assert_eq!(
        sanitize_single_line_text(&padded_opts[0].id),
        valid_recommended_option_id(&padded_ev, &padded_labels).expect("id")
    );

    let dismiss_card: RoomOwnerCard = de(
        r#"{"cardId":"c-dis","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"d","optionsJson":"[{\"optionId\":\" opt-dis \",\"actionKind\":\"dismiss\",\"label\":\"닫기\"}]","evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-dis\",\"reason\":\"지금 닫기\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":1}]}}"}"#,
    );
    let dismiss_opt: RoomActionProposalOption =
        de(r#"{"optionId":" opt-dis ","actionKind":"dismiss","label":"닫기"}"#);
    let dismiss_ctx = RoomDecisionEvidenceContext::from_card(
        &dismiss_card,
        &[(RoomActionKind::Dismiss, dismiss_opt)],
    );
    assert_eq!(
        dismiss_ctx.recommended_option_id().as_deref(),
        Some("opt-dis")
    );
}

#[test]
fn dc2_triangulation_canonical_wire_mode_off_proposer_rule_and_split_diff() {
    let labels = HashMap::from([
        ("opt-1".to_string(), "새 브랜치 코딩 시작".to_string()),
        ("opt-2".to_string(), "시장조사 문서 저장".to_string()),
    ]);
    let rec_json = r#""recommendation":{"optionId":"opt-1","reason":"근거가 충분합니다","evidence":[{"kind":"file_line","path":"src/a.rs","line":10}]}"#;

    let agree_ev: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[{{"source":"proposer","optionId":"opt-1","reason":"안 1 제안","evidenceRefs":["file:src/a.rs:10"]}},{{"source":"provider:codex","optionId":"opt-1","reason":"동일 판단","evidenceRefs":["file:src/a.rs:10"]}}],"evidenceCheck":{{"verified":["file:src/a.rs:10"],"failed":[]}}}}}}"#
    ));
    let agree_view = build_triangulation_view(&agree_ev, &labels).expect("agree view");
    assert_eq!(agree_view.outcome, TriangulationOutcome::Agree);
    assert_eq!(agree_view.outcome_label, "합의");
    assert_eq!(
        agree_view.independence_label.as_deref(),
        Some("다른 프로바이더 교차 확인")
    );
    assert!(agree_view.split_option_ids.is_empty());
    assert_eq!(agree_view.votes.len(), 2);
    assert_eq!(agree_view.votes[0].source_label, "제안자");
    assert_eq!(agree_view.votes[1].source_label, "codex 확인");
    assert!(
        agree_view
            .votes
            .iter()
            .flat_map(|v| &v.evidence_refs)
            .all(|r| !r.is_diff)
    );
    assert_eq!(
        agree_view.evidence_check_summary.as_deref(),
        Some("파일 확인 1건")
    );
    assert!(!can_trigger_manual_triangulation(&agree_ev, &labels));

    let split_ev: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"manual","independence":"same_provider","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","reason":"안 1 근거","evidenceRefs":["file:src/shared.rs:1","file:src/only_a.rs:2"]}},{{"source":"paraphrase","optionId":"opt-2","reason":"안 2 근거","evidenceRefs":["file:src/shared.rs:1\u200B","file:src/only_b.rs:9"]}},{{"source":"provider:agy","optionId":"opt-ghost","reason":"목록 외 옵션","evidenceRefs":["file:src/shared.rs:1"]}}],"evidenceCheck":{{"verified":["file:src/shared.rs:1"],"failed":["file:src/only_b.rs:9 (line_out_of_range)"]}}}}}}"#
    ));
    let split_view = build_triangulation_view(&split_ev, &labels).expect("split view");
    assert_eq!(split_view.outcome, TriangulationOutcome::Split);
    assert_eq!(split_view.outcome_label, "갈림");
    assert_eq!(
        split_view.independence_label.as_deref(),
        Some("같은 프로바이더 확인")
    );
    assert_eq!(split_view.votes.len(), 2);
    assert_eq!(split_view.split_option_ids, vec!["opt-1", "opt-2"]);
    assert_eq!(split_view.votes[1].source_label, "재질의 확인");
    assert!(!split_view.votes[0].evidence_refs[0].is_diff);
    assert!(split_view.votes[0].evidence_refs[1].is_diff);
    assert!(!split_view.votes[1].evidence_refs[0].is_diff);
    assert!(split_view.votes[1].evidence_refs[1].is_diff);
    assert_eq!(
        split_view.evidence_check_summary.as_deref(),
        Some("파일 확인 1건 · 파일 불일치 1건")
    );
    assert!(!can_trigger_manual_triangulation(&split_ev, &labels));

    let abstain_ev: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"auto","independence":"same_provider","outcome":"abstain","votes":[{{"source":"proposer","optionId":"opt-1","reason":"안 1 제안","evidenceRefs":["file:src/a.rs:10"]}}]}}}}"#
    ));
    let abstain_view = build_triangulation_view(&abstain_ev, &labels).expect("abstain view");
    assert_eq!(abstain_view.outcome, TriangulationOutcome::Abstain);
    assert_eq!(abstain_view.outcome_label, "교차 확인 실패");
    assert!(!abstain_view.outcome_label.contains("합의"));
    assert_eq!(
        abstain_view.independence_label.as_deref(),
        Some("같은 프로바이더 확인")
    );
    assert!(abstain_view.split_option_ids.is_empty());
    assert!(can_trigger_manual_triangulation(&abstain_ev, &labels));

    let off_ev: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"off","independence":"cross_provider","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","reason":"A"}},{{"source":"provider:codex","optionId":"opt-2","reason":"B"}}]}}}}"#
    ));
    assert!(build_triangulation_view(&off_ev, &labels).is_none());
    assert!(valid_split_option_ids(&off_ev, &labels).is_empty());
    assert!(!can_trigger_manual_triangulation(&off_ev, &labels));

    let off_only_ev: CardEvidence =
        de(r#"{"triangulation":{"mode":"off","independence":"cross_provider","outcome":"agree"}}"#);
    let opts_only: Vec<GenUiOption> = de(r#"[{"id":"opt-1","title":"안 1"}]"#);
    assert!(!genui_choice_has_evidence(
        &opts_only,
        GenUiDecisionEvidenceRef {
            evidence: &off_only_ev,
            block_claims: &OptionClaims::default(),
        },
    ));

    for bad_tri in [
        r#"{"mode":" auto ","independence":"cross_provider","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"AUTO","independence":"cross_provider","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"force","independence":"cross_provider","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","independence":"cross_provider","outcome":" agree ","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","independence":"cross_provider","outcome":"AGREE","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","independence":"cross_provider","outcome":"insufficient","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","independence":"cross_provider","outcome":"error","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
    ] {
        let ev: CardEvidence = de(&format!(r#"{{{rec_json},"triangulation":{bad_tri}}}"#));
        assert!(
            build_triangulation_view(&ev, &labels).is_none(),
            "reject non-canonical {bad_tri}"
        );
    }

    let bad_ind_ev: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"auto","independence":" same_provider ","outcome":"agree","votes":[{{"source":"proposer","optionId":"opt-1"}},{{"source":"provider:codex","optionId":"opt-1"}}]}}}}"#
    ));
    let bad_ind_view = build_triangulation_view(&bad_ind_ev, &labels).expect("bad ind view");
    assert_eq!(bad_ind_view.independence_label, None);

    for invalid_vote_tri in [
        r#"{"mode":"auto","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","outcome":"split","votes":[{"source":"proposer","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"},{"source":"provider:codex","optionId":"opt-2"}]}"#,
        r#"{"mode":"auto","outcome":"split","votes":[{"source":"proposer","optionId":"opt-1"},{"source":"provider:codex","optionId":"opt-1"}]}"#,
        r#"{"mode":"auto","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1"},{"source":"provider:codex","optionId":"opt-ghost"}]}"#,
        r#"{"mode":"auto","outcome":"split","votes":[{"source":"proposer","optionId":"opt-1"},{"source":"proposer","optionId":"opt-2"}]}"#,
    ] {
        let ev: CardEvidence = de(&format!(
            r#"{{{rec_json},"triangulation":{invalid_vote_tri}}}"#
        ));
        assert!(
            build_triangulation_view(&ev, &labels).is_none(),
            "reject invalid votes {invalid_vote_tri}"
        );
    }

    let ghost_proposer_only: CardEvidence = de(
        r#"{"triangulation":{"mode":"auto","outcome":"abstain","votes":[{"source":"proposer","optionId":"opt-ghost"}]}}"#,
    );
    assert!(build_triangulation_view(&ghost_proposer_only, &labels).is_none());

    let third_and_empty_split: CardEvidence = de(&format!(
        r#"{{{rec_json},"triangulation":{{"mode":"auto","outcome":"split","votes":[{{"source":"proposer","optionId":"opt-1","evidenceRefs":["file:src/shared.rs:1"]}},{{"source":"provider:codex","optionId":"opt-2","evidenceRefs":["file:src/shared.rs:1"]}},{{"source":"provider:agy","optionId":"opt-1","evidenceRefs":["file:src/extra.rs:9"]}},{{"source":"","optionId":"","reason":"","evidenceRefs":[]}}]}}}}"#
    ));
    let stable_split = build_triangulation_view(&third_and_empty_split, &labels).expect("stable");
    assert_eq!(stable_split.votes.len(), 2);
    assert!(
        stable_split
            .votes
            .iter()
            .flat_map(|v| &v.evidence_refs)
            .all(|r| !r.is_diff)
    );

    let room_non_renderable_tri: RoomOwnerCard = de(
        r#"{"cardId":"c-nrt","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"n","status":"pending","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{\"triangulation\":{\"mode\":\"auto\",\"outcome\":\"agree\",\"votes\":[{\"source\":\"proposer\",\"optionId\":\"opt-1\"}]}}"}"#,
    );
    let nrt_opt: RoomActionProposalOption =
        de(r#"{"optionId":"opt-1","actionKind":"save_research_artifact","label":"저장"}"#);
    let nrt_ctx = RoomDecisionEvidenceContext::from_card(
        &room_non_renderable_tri,
        &[(RoomActionKind::SaveResearchArtifact, nrt_opt)],
    );
    assert_eq!(nrt_ctx.state, S::MissingEvidence);

    let bad_rec_only: CardEvidence = de(
        r#"{"recommendation":{"optionId":"opt-missing","reason":"없는 옵션","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}"#,
    );
    assert!(!genui_choice_has_evidence(
        &opts_only,
        GenUiDecisionEvidenceRef {
            evidence: &bad_rec_only,
            block_claims: &OptionClaims::default(),
        },
    ));

    let no_proposer_rec = CardEvidence::default();
    assert!(!can_trigger_manual_triangulation(&no_proposer_rec, &labels));

    let single_verifier_without_proposer: CardEvidence = de(
        r#"{"triangulation":{"mode":"manual","independence":"cross_provider","outcome":"split","votes":[{"source":"provider:codex","optionId":"opt-2","reason":"단독 투표"}]}}"#,
    );
    assert!(build_triangulation_view(&single_verifier_without_proposer, &labels).is_none());
    assert!(valid_split_option_ids(&single_verifier_without_proposer, &labels).is_empty());
    assert!(!can_trigger_manual_triangulation(
        &single_verifier_without_proposer,
        &labels
    ));
    assert!(build_triangulation_view(&agree_ev, &HashMap::new()).is_none());

    assert_eq!(format_triangulation_source_label("proposer"), "제안자");
    assert_eq!(
        format_triangulation_source_label("paraphrase"),
        "재질의 확인"
    );
    assert_eq!(
        format_triangulation_source_label("provider:codex"),
        "codex 확인"
    );
    for spoof in [
        " proposer ",
        "PROPOSER",
        "\u{202E}proposer",
        " paraphrase ",
        "PARAPHRASE",
        " provider:codex ",
        "PROVIDER:codex",
        "provider:   ",
        "\u{200B}",
        "제안자",
        "재질의 확인",
        "확신",
        "정답",
        "검증됨 ✓",
        "provider:확신",
        "provider:정답",
        "provider:검증됨",
        "provider:ActionDescriptor",
        "provider:a b",
        "provider:\u{202E}codex",
        "arbitrary-text",
    ] {
        assert_eq!(
            format_triangulation_source_label(spoof),
            TRIANGULATION_SOURCE_FALLBACK_KO,
            "spoof `{spoof}`"
        );
    }
    assert!(
        format_triangulation_source_label("provider:very_long_provider_slug_0123456789")
            .ends_with("… 확인")
    );

    let mut all_copy: Vec<String> = [
        TRIANGULATION_BUTTON_LABEL,
        TRIANGULATION_SPLIT_BADGE_KO,
        TRIANGULATION_SOURCE_PROPOSER_KO,
        TRIANGULATION_SOURCE_PARAPHRASE_KO,
        TRIANGULATION_SOURCE_FALLBACK_KO,
        TRIANGULATION_DIFF_CHIP_KO,
        TRIANGULATION_CHECK_VERIFIED_CHIP_KO,
        TRIANGULATION_CHECK_FAILED_CHIP_KO,
        TRIANGULATION_IN_FLIGHT_KO,
        TriangulationOutcome::Agree.display_label(),
        TriangulationOutcome::Split.display_label(),
        TriangulationOutcome::Abstain.display_label(),
        TriangulationIndependence::CrossProvider.display_label(),
        TriangulationIndependence::SameProvider.display_label(),
    ]
    .into_iter()
    .map(str::to_string)
    .collect();
    all_copy.extend(format_evidence_check_summary(2, 1));
    for text in &all_copy {
        assert!(!contains_forbidden_triangulation_wording(text), "{text}");
        assert!(
            ["확신", "정답", "검증됨", "✓"]
                .iter()
                .all(|w| !text.contains(w)),
            "forbidden `{text}`"
        );
    }

    let room_split: RoomOwnerCard = de(
        r#"{"cardId":"c-tri","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"t","status":"pending","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"코딩\"},{\"optionId\":\"opt-2\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"안 1\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":1}]},\"triangulation\":{\"mode\":\"auto\",\"independence\":\"same_provider\",\"outcome\":\"split\",\"votes\":[{\"source\":\"proposer\",\"optionId\":\"opt-1\",\"reason\":\"A\",\"evidenceRefs\":[\"file:src/a.rs:1\"]},{\"source\":\"paraphrase\",\"optionId\":\"opt-2\",\"reason\":\"B\",\"evidenceRefs\":[\"file:src/b.rs:2\"]}]}}"}"#,
    );
    let room_committed: RoomOwnerCard = de(
        r#"{"cardId":"c-done","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"t","status":"committed","committedAction":"save_research_artifact","optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"안 1\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":1}]}}"}"#,
    );
    let choice_split: GenUiBlock = de(
        r#"{"blockId":"blk-tri","kind":"choice_list","title":"선택","content":{"options":[{"id":"a","title":"안 A"},{"id":"b","title":"안 B"}],"recommendation":{"optionId":"a","reason":"근거","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]},"triangulation":{"mode":"auto","independence":"cross_provider","outcome":"split","votes":[{"source":"proposer","optionId":"a","reason":"A","evidenceRefs":["file:src/a.rs:1"]},{"source":"provider:claude","optionId":"b","reason":"B","evidenceRefs":["file:src/b.rs:2"]}]}}}"#,
    );
    let cb = GenUiCallbacks::default();
    let noop_room: RoomActionProposalTriangulateHandler = Arc::new(|_, _| {});
    let noop_choice: GenUiTriangulateHandler = Arc::new(|_| {});
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let pal = ThemePalette::for_mode(mode);
        assert!(render_triangulation_section(&agree_ev, &labels, pal).is_some());
        assert!(render_triangulation_section(&split_ev, &labels, pal).is_some());
        assert!(render_triangulation_section(&abstain_ev, &labels, pal).is_some());
        assert!(render_triangulation_section(&off_ev, &labels, pal).is_none());
        let rctx = RoomActionProposalRenderCtx {
            card_ix: 0,
            bot_name: "기획 봇",
            now_ms: 1_750_000_000_000,
            in_flight: false,
            enabled: true,
            palette: pal,
            on_select: None,
        };
        let _ = render_room_action_proposal_card_with_triangulate(
            &room_split,
            &rctx,
            Some(Arc::clone(&noop_room)),
            false,
        );
        let _ = render_room_action_proposal_card_with_triangulate(
            &room_committed,
            &rctx,
            Some(Arc::clone(&noop_room)),
            false,
        );
        let mut gctx = GenUiRenderContext::new("설계 봇", pal, &cb);
        gctx.on_triangulate = Some(Arc::clone(&noop_choice));
        let _ = render_genui_block(&choice_split, &gctx);
    }
}

#[test]
fn core_grounding_codes_render_korean_labels() {
    let labels = HashMap::from([("a".to_string(), "안 A".to_string())]);
    for (code, suffix) in [
        ("file_not_found", "(파일 없음)"),
        ("line_out_of_range", "(줄 범위 밖)"),
    ] {
        let item: UnverifiedItem = de(&format!(
            r#"{{"text":"근거","optionId":"a","field":"pros","origin":"host","code":"{code}"}}"#
        ));
        let row = format_unverified_row(&item, &labels).expect("row");
        assert!(row.text.ends_with(suffix), "{}", row.text);
    }
}

#[test]
fn core_choice_surface_confirm_follows_selection_in_render() {
    use crate::genui_view::{GenUiClickProbe, clear_form_draft_values, set_form_draft_field};
    use desk_protocol::InlineGenUiBlock;

    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(
            "../../../../design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json",
        ))
        .expect("fixture"),
    )
    .expect("fixture json");
    let entry = InlineGenUiBlock::list_from_item(
        &serde_json::json!({ "genuiBlocks": fixture["expected"]["genuiBlocks"] }),
    )
    .remove(0);
    let (scope, block_id) = ("sess-dc3", "item-dc3:a2ui:0");
    clear_form_draft_values(scope, block_id);
    let block = entry.to_genui_block(block_id).expect("block");
    let surface = entry.choice_surface(block_id).expect("surface");
    let callbacks = GenUiCallbacks {
        on_select_choice: Some(Arc::new(|_, _| {})),
        ..Default::default()
    };
    let render_keys = || {
        let probe: GenUiClickProbe = Default::default();
        let mut ctx = GenUiRenderContext::new("AgentFlow", &DARK_PALETTE, &callbacks);
        ctx.scope_key = Some(scope);
        ctx.core_choice_surface = Some(&surface);
        ctx.click_probe = Some(Arc::clone(&probe));
        let _ = render_genui_block(&block, &ctx);
        let keys: Vec<String> = probe.lock().unwrap().keys().cloned().collect();
        keys
    };

    let before = render_keys();
    assert!(before.contains(&format!("genui-choice-pick:{block_id}:a")));
    assert!(!before.iter().any(|k| k.starts_with("genui-choice-confirm")));

    set_form_draft_field(scope, block_id, "selectedChoice", "a");
    let after = render_keys();
    assert!(after.contains(&format!("genui-choice-confirm:{block_id}")));
    clear_form_draft_values(scope, block_id);
}

#[test]
fn grounding_skipped_note_renders_only_when_positive() {
    assert_eq!(format_grounding_skipped(0), None);
    assert_eq!(
        format_grounding_skipped(3).as_deref(),
        Some("검사 생략 3건")
    );
}

#[test]
fn room_card_context_keeps_grounding_skipped_count() {
    let card: RoomOwnerCard = de(
        r#"{"cardId":"c-gs","kind":"action_proposal","roomId":"r1","chainId":"ch1","reason":"g","optionsJson":"[]","evidenceJson":{"groundingSkipped":3}}"#,
    );
    let ctx = RoomDecisionEvidenceContext::from_card(&card, &[]);
    assert_eq!(ctx.state, S::Present);
    assert_eq!(ctx.evidence.grounding_skipped, 3);
}

fn conversation_ref_fixture(name: &str) -> serde_json::Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../design/fixtures/decision-cards/conversation-ref")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).expect("fixture")).expect("fixture json")
}

#[test]
fn conversation_ref_chips_match_shared_fixtures() {
    let verification = conversation_ref_fixture("01-quote-verification.json");
    let mut checked = 0;
    for case in verification["cases"].as_array().expect("cases") {
        let Some(chips) = case["expected"]["chips"].as_array() else {
            continue;
        };
        let stored: Vec<EvidenceItem> =
            serde_json::from_value(case["expected"]["evidence"].clone()).expect("evidence");
        assert_eq!(stored.len(), chips.len(), "{}", case["id"]);
        for (item, chip) in stored.iter().zip(chips) {
            let view = format_evidence_item(item).expect("chip");
            assert_eq!(view.kind_label, "대화", "{}", case["id"]);
            assert_eq!(view.primary_line, chip.as_str().expect("chip str"));
            checked += 1;
        }
    }
    assert_eq!(checked, 14, "fixture chip cases");

    let stored = conversation_ref_fixture("03-stored-evidence-chips.json");
    assert_eq!(stored["unverifiedCases"].as_array().unwrap().len(), 4);
    for case in stored["cases"].as_array().expect("cases") {
        let item: EvidenceItem = serde_json::from_value(case["evidence"].clone()).expect("item");
        let expected = &case["expected"];
        match format_evidence_item(&item) {
            Some(view) => {
                assert!(expected["valid"].as_bool().unwrap(), "{}", case["id"]);
                assert_eq!(view.kind_label, expected["chip"]["label"].as_str().unwrap());
                assert_eq!(
                    view.primary_line,
                    expected["chip"]["primary"].as_str().unwrap()
                );
                assert_eq!(
                    view.note_line.as_deref(),
                    expected["chip"]["secondary"].as_str(),
                    "{}",
                    case["id"]
                );
                assert!(view.title_line.is_none() && view.output_lines.is_empty());
            }
            None => assert!(!expected["valid"].as_bool().unwrap(), "{}", case["id"]),
        }
    }

    let labels = HashMap::new();
    for case in stored["unverifiedCases"].as_array().expect("cases") {
        let item: UnverifiedItem = serde_json::from_value(case["item"].clone()).expect("item");
        let row = format_unverified_row(&item, &labels).expect("row");
        assert_eq!(row.text, case["expectedText"].as_str().unwrap());
    }
}

#[test]
fn conversation_ref_in_stored_block_renders_as_evidence_chip() {
    let block: GenUiBlock = de(
        r#"{"blockId":"blk-cr","kind":"choice_list","title":"안 선택","content":{"options":[{"id":"a","title":"안 A","impact":[
            {"text":"사용자 제약을 지킨다","evidence":[{"kind":"conversation_ref","messageId":"u2","quote":"무중단으로 해 주세요"}]},
            {"text":"삭제된 인용","evidence":[{"kind":"conversation_ref","quote":"[삭제된 인용]"}]},
            {"text":"빈 인용","evidence":[{"kind":"conversation_ref","quote":"  "}]}
        ]}]}}"#,
    );
    let impact = &block.options()[0].impact;
    assert_eq!(impact.len(), 2);
    let chips = format_claims(impact);
    assert_eq!(chips[0].evidence[0].primary_line, "“무중단으로 해 주세요”");
    assert_eq!(chips[1].evidence[0].primary_line, "“[삭제된 인용]”");
    assert_eq!(
        block.decision_evidence().unverified[0].code.as_deref(),
        Some("invalid_evidence")
    );
}

#[test]
fn conversation_ref_in_client_parsed_block_is_unverified_not_evidence() {
    let fence = r#"{"kind":"choice_list","title":"안 선택","options":[{"id":"a","title":"안 A","impact":[{"text":"사용자가 요구함","evidence":[{"kind":"conversation_ref","messageId":"u1","quote":"무중단으로 해 주세요"}]}]}]}"#;
    let parsed = parse_inline_a2ui_block("blk-nh", fence).expect("parsed");
    assert!(parsed.options()[0].impact.is_empty());
    let unverified = parsed.decision_evidence().unverified;
    assert_eq!(unverified.len(), 1);
    assert_eq!(unverified[0].code.as_deref(), Some("invalid_evidence"));
    let row = format_unverified_row(&unverified[0], &HashMap::new()).expect("row");
    assert!(row.text.ends_with("(근거 형식 오류)"), "{}", row.text);
}

#[test]
fn provenance_notice_depends_on_host_verification() {
    assert_eq!(
        evidence_provenance_notice_ko(BlockProvenance::HostStored),
        "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인"
    );
    assert_eq!(
        evidence_provenance_notice_ko(BlockProvenance::ClientParsed),
        "에이전트 제시 근거 · 호스트는 형식만 확인"
    );
}

#[test]
fn client_parsed_inline_blocks_are_not_host_verified() {
    use crate::genui_view::resolve_inline_a2ui_block;

    let toggle = r#"{"kind":"toggle_group","toggles":[{"id":"t","label":"T","enabled":true}]}"#;
    let parsed = resolve_inline_a2ui_block("item:a2ui:0", toggle, &[], 0).expect("parsed");
    assert_eq!(parsed.provenance, BlockProvenance::ClientParsed);
    let callbacks = GenUiCallbacks::default();
    let ctx = GenUiRenderContext::new("AgentFlow", &DARK_PALETTE, &callbacks);
    assert_eq!(ctx.provenance, BlockProvenance::ClientParsed);
}

#[test]
fn conversation_ref_quote_is_cleaned_before_validity_and_display() {
    for raw in ["\u{200B}", "\u{FEFF}", "\u{7}", "\u{202E}", " \t "] {
        let item = EvidenceItem {
            kind: "conversation_ref".into(),
            quote: Some(raw.into()),
            ..Default::default()
        };
        assert!(format_evidence_item(&item).is_none(), "{raw:?}");
        assert!(
            !desk_protocol::decision_evidence::is_valid_stored_evidence_item(&item),
            "{raw:?}"
        );
    }
    let item = EvidenceItem {
        kind: "conversation_ref".into(),
        quote: Some("a\u{202E}b".into()),
        ..Default::default()
    };
    assert_eq!(
        format_evidence_item(&item).expect("chip").primary_line,
        "“ab”"
    );
    assert!(desk_protocol::decision_evidence::is_valid_stored_evidence_item(&item));
    let embedded = EvidenceItem {
        kind: "conversation_ref".into(),
        quote: Some("월\u{202e} 5만원\n이하\t유지".into()),
        ..Default::default()
    };
    assert_eq!(
        format_evidence_item(&embedded).expect("chip").primary_line,
        "“월 5만원이하유지”"
    );
}

#[test]
fn vote_refs_use_display_labels_for_conversation_refs() {
    let fx = conversation_ref_fixture("03-stored-evidence-chips.json");
    let cases = fx["voteRefCases"].as_array().expect("voteRefCases");
    assert!(!cases.is_empty());
    for case in cases {
        assert_eq!(
            format_vote_ref(case["ref"].as_str().unwrap()),
            case["display"].as_str().unwrap(),
            "{}",
            case["id"]
        );
    }
    let dedup = fx["voteRefDedupCases"]
        .as_array()
        .expect("voteRefDedupCases");
    assert!(!dedup.is_empty());
    for case in dedup {
        let refs: Vec<String> = serde_json::from_value(case["refs"].clone()).unwrap();
        let want: Vec<String> = serde_json::from_value(case["display"].clone()).unwrap();
        assert_eq!(dedup_vote_refs(&refs, 16), want, "{}", case["id"]);
    }
}

#[test]
fn split_votes_with_different_conversation_refs_are_not_flagged_as_differing() {
    let labels = HashMap::from([
        ("a".to_string(), "안 A".to_string()),
        ("b".to_string(), "안 B".to_string()),
    ]);
    let ev: CardEvidence = de(
        r#"{"recommendation":{"optionId":"a","reason":"r","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]},"triangulation":{"mode":"manual","independence":"same_provider","outcome":"split","votes":[{"source":"proposer","optionId":"a","reason":"x","evidenceRefs":["conv:verified:m1","file:src/a.rs:1"]},{"source":"provider:codex","optionId":"b","reason":"y","evidenceRefs":["conv:verified:m2","file:src/b.rs:2"]}]}}"#,
    );
    let view = build_triangulation_view(&ev, &labels).expect("view");
    let flagged: Vec<(&str, bool)> = view
        .votes
        .iter()
        .flat_map(|v| v.evidence_refs.iter().map(|r| (r.text.as_str(), r.is_diff)))
        .collect();
    assert!(flagged.contains(&("대화 인용", false)), "{flagged:?}");
    assert!(flagged.contains(&("file:src/a.rs:1", true)), "{flagged:?}");
    assert!(
        !flagged.iter().any(|(t, _)| t.starts_with("conv:")),
        "{flagged:?}"
    );
}
