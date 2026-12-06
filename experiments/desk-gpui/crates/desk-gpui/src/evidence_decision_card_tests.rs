use std::collections::HashMap;

use desk_protocol::decision_evidence::EVIDENCE_OUTPUT_DISPLAY_LINES;
use desk_protocol::{
    CardEvidence, EvidenceItem, GenUiBlock, GenUiOption, OptionClaims, RoomCardEvidenceState as S,
    RoomOwnerCard, UnverifiedItem,
};
use serde::de::DeserializeOwned;

use crate::evidence_decision_card::*;
use crate::genui_view::{GenUiCallbacks, parse_inline_a2ui_block, render_genui_block_default};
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
        ("future_kind", "확장 메모", None, None),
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
    assert_eq!(valid_recommended_option_id(&ev_ok, &labels), Some("opt-1"));
    assert_eq!(valid_recommended_option_id(&ev_no, &labels), None);

    let dup: Vec<GenUiOption> = de(r#"[{"id":"a","title":"첫째"},{"id":"a","title":"둘째"}]"#);
    let dup_labels = build_genui_option_labels(&dup);
    assert_eq!(dup_labels.get("a").map(String::as_str), Some("첫째"));

    let mut copy: Vec<String> = [
        EVIDENCE_PROVENANCE_NOTICE_KO,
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
    assert!(parse_inline_a2ui_block("blk-f", inline_form).is_none());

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
        assert!(render_unverified_section(&ee, &el, pal).is_none());
        assert!(render_genui_evidence_header(&ee, false, &el, pal).is_none());
    }
}
