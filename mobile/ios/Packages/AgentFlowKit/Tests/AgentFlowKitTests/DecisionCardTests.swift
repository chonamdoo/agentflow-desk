import AgentFlowAGUI
@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

final class DecisionCardTests: XCTestCase {
    private func decodeObj(_ raw: String) throws -> [String: JsonValue] {
        try JSONDecoder().decode([String: JsonValue].self, from: Data(raw.utf8))
    }

    private func decodeRoomCard(_ raw: String) throws -> RoomOwnerCard {
        try XCTUnwrap(SurfaceMapper.roomOwnerCard(try JSONDecoder().decode(RoomOwnerCardDTO.self, from: Data(raw.utf8)), fallbackRoomId: "room-1"))
    }

    func testSafeWebUrlAndFileLinePathRejectUnsafeInputs() throws {
        for raw in ["https://example.com/docs/spec", "http://example.org/path?q=1", "https://1.1.1.1/dns", "https://[2606:4700:4700::1111]/dns"] {
            XCTAssertNotNil(DecisionEvidenceValidator.safeWebURL(raw), "Expected valid URL: \(raw)")
        }
        let blockedUrls = [
            "javascript:alert(1)", "JAVASCRIPT:alert(1)", "data:text/html,<h1>x</h1>", "file:///etc/passwd",
            "ftp://example.com/file", "https://user:pass@example.com/secret", "https://@example.com/secret",
            "http://localhost/admin", "http://api.localhost/v1", "http://LOCALHOST./admin", "http://localhost../admin",
            "https://host.local/x", "https://svc.internal/x", "https://node.ts.net/x", "http://example..com/",
            "http://127.0.0.1:8080/x", "http://10.0.0.1/x", "http://169.254.169.254/latest",
            "http://100.64.0.1/", "http://2130706433/", "http://[::1]/x", "http://[fd00::1]/x",
            "http://[fe80::1]/x", "http://[::ffff:127.0.0.1]/x", "http://[2606:4700:4700::1111%25lo0]/x",
            "http://localhost%0a/admin", "http://localhost%00.example.com/", "http://127.0.0.1%09/x",
            "http://%ef%bd%8c%ef%bd%8f%ef%bd%83%ef%bd%81%ef%bd%8c%ef%bd%88%ef%bd%8f%ef%bd%83%ef%bd%94/",
            "http://localhost%e3%80%82example.com/", "http://\u{FF4C}\u{FF4F}\u{FF43}\u{FF41}\u{FF4C}\u{FF48}\u{FF4F}\u{FF53}\u{FF54}/",
            "http://a\u{3002}localhost/", "https://example.com/a\nb", "https://example.com/a\tb",
            "https://example.com/a\u{0000}b", "https://example.com/a\u{001B}b", "https://example.com/a\u{202E}b",
            "https://example.com/a\u{E0001}b", ""
        ]
        for raw in blockedUrls {
            XCTAssertNil(DecisionEvidenceValidator.safeWebURL(raw), "Expected blocked URL: \(raw)")
            XCTAssertNil(DecisionEvidenceItem(kind: "link", url: raw, title: "bad").safeExternalURL)
        }
        let badLinkJson = #"""
        {"blockId":"blk-bad-link","kind":"choice_list","title":"링크 검증","options":[
          {"id":"opt-1","title":"옵션 1","pros":[{"text":"위험 링크 주장","evidence":[
            {"kind":"link","url":"javascript:alert(1)"},{"kind":"link","url":"data:text/html,x"},{"kind":"link","url":"file:///etc/passwd"}
          ]}]}
        ]}
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-bad-link", activityType: "genui", content: try decodeObj(badLinkJson), timestamp: 1), agentName: "봇"))
        XCTAssertTrue(block.options[0].claims.pros.isEmpty)
        XCTAssertEqual(block.decisionEvidence.unverified.first?.code, "invalid_evidence")
        XCTAssertNotNil(DecisionEvidenceValidator.validateFileLinePath("server-rs/crates/af-desk-server/src/agy_routing.rs"))
        for bad in ["/etc/passwd", "~/secret.txt", "../outside.rs", "a/b/../c.rs", "https://example.com/a.rs", "C:\\Windows\\win.ini", "src/a\nb.rs", "src/a\u{202E}b.rs", "   "] {
            XCTAssertNil(DecisionEvidenceValidator.validateFileLinePath(bad), "Expected blocked path: \(bad)")
        }
    }

    func testUnknownMissingAndMalformedFieldsDegradeCleanlyToPlainCard() throws {
        let unknownTriJson = #"""
        {"blockId":"blk-unknown","kind":"choice_list","title":"미지 필드","options":[
          {"id":"a","title":"옵션 A","impact":[{"text":"미래 근거","evidence":[{"kind":"future_trace","note":"trace-42"}]}]}
        ],"recommendation":{"optionId":"missing","reason":"없는 옵션","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]},
        "triangulation":{"mode":"future","independence":"quantum","outcome":"consensus_v2","votes":["bad"]}}
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-unknown", activityType: "genui", content: try decodeObj(unknownTriJson), timestamp: 1), agentName: "봇"))
        let pres = DecisionCardPresentation(block: block)
        XCTAssertNil(pres.triangulation); XCTAssertNil(pres.recommendation)
        XCTAssertFalse(pres.allVisibleTexts.contains { $0.contains("합의") })
        XCTAssertEqual(pres.optionClaimsById["a"]?.impact.first?.evidence.first?.chipLabelKo, "future_trace")
        XCTAssertEqual(pres.optionClaimsById["a"]?.impact.first?.evidence.first?.formattedPrimaryText, "trace-42")
        XCTAssertEqual(pres.unverifiedItems.first?.codeNote, "(추천 대상 옵션 없음)")

        let corruptCard = try decodeRoomCard(#"""
        {"cardId":"c-bad","kind":"action_proposal","roomId":"room-1","reason":"손상","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\",\"impact\":\"bad\"}]","evidenceJson":"{broken"}
        """#)
        XCTAssertEqual(corruptCard.evidenceState, .legacy); XCTAssertTrue(DecisionCardPresentation(roomCard: corruptCard).isEmpty)

        let unknownOnlyCard = try decodeRoomCard(#"""
        {"cardId":"c-unk","kind":"action_proposal","roomId":"room-1","reason":"미지","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]",
         "evidenceJson":"{\"futureFeature\":true,\"triangulation\":{\"outcome\":\"future_outcome\"}}"}
        """#)
        XCTAssertEqual(unknownOnlyCard.evidenceState, .legacy); XCTAssertNil(unknownOnlyCard.decisionEvidence.triangulation)
        XCTAssertTrue(DecisionCardPresentation(roomCard: unknownOnlyCard).isEmpty)

        let forbidden = GenUiBlock(id: "blk-forb", rawKind: "approval_button", agentName: "봇", title: "승인", plainTextFallback: "일반 텍스트", decisionEvidence: DecisionCardEvidence(triangulation: DecisionCardTriangulation(outcome: .agree)))
        XCTAssertEqual(GenUiGateEvaluator.evaluate(forbidden), .fallbackToPlainText(reason: "forbidden_kind:approval_button", text: "일반 텍스트"))
    }

    func testHostileParityFixesForTriangulationContainerFormOptionsAndLineEnd() throws {
        let modeOffCard = try decodeRoomCard(#"""
        {"cardId":"c-off","kind":"action_proposal","roomId":"room-1","reason":"off","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]",
         "evidenceJson":{"triangulation":{"mode":"off","independence":"cross_provider","outcome":"agree","votes":[{"source":"proposer","optionId":"opt-1","reason":"동의"}]}}}
        """#)
        XCTAssertEqual(modeOffCard.evidenceState, .legacy)
        XCTAssertNil(DecisionCardPresentation(roomCard: modeOffCard).triangulation)

        let modeAutoUpperCard = try decodeRoomCard(#"""
        {"cardId":"c-upper","kind":"action_proposal","roomId":"room-1","reason":"upper","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]",
         "evidenceJson":{"triangulation":{"mode":"AUTO","independence":"same_provider","outcome":"agree","votes":[]}}}
        """#)
        XCTAssertEqual(modeAutoUpperCard.evidenceState, .legacy)
        XCTAssertNil(DecisionCardPresentation(roomCard: modeAutoUpperCard).triangulation)

        let directOffTri = DecisionCardTriangulation(mode: .off, independence: .crossProvider, outcome: .agree)
        let normDirectOff = DecisionEvidenceValidator.normalizeStoredDecision(
            optionEntries: [],
            blockClaims: DecisionOptionClaims(),
            rawEvidence: DecisionCardEvidence(triangulation: directOffTri)
        )
        XCTAssertNil(normDirectOff.evidence.triangulation)

        let spoofVoteCard = try decodeRoomCard(#"""
        {"cardId":"c-spoof-vote","kind":"action_proposal","roomId":"room-1","reason":"spoof","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"},{\"optionId\":\"opt-2\",\"actionKind\":\"dismiss\",\"label\":\"보류\"}]",
         "evidenceJson":{"triangulation":{"mode":"manual","independence":"same_provider","outcome":"split","votes":[
           {"source":"proposer\u202e","optionId":"opt-1","reason":"사유 1","evidenceRefs":["src/a.rs:1"]},
           {"source":" provider:bot","optionId":"opt-2","reason":"사유 2","evidenceRefs":["src/b.rs:2"]}
         ],"evidenceCheck":{"verified":[],"failed":[]}}}}
        """#)
        let spoofPres = DecisionCardPresentation(roomCard: spoofVoteCard)
        XCTAssertEqual(spoofPres.triangulation?.outcomeLabel, "갈림")
        XCTAssertFalse(spoofPres.triangulation?.votes.contains(where: { $0.sourceLabel == "제안자" }) == true)
        XCTAssertFalse(spoofPres.triangulation?.votes.contains(where: { $0.sourceLabel == "bot 확인" }) == true)
        XCTAssertNotEqual(DecisionTriangulationVote(source: "proposer\u{202E}", optionId: "opt-1").sourceLabelKo, "제안자")
        XCTAssertNotEqual(DecisionTriangulationVote(source: " provider:bot", optionId: "opt-2").sourceLabelKo, "bot 확인")

        let contentPayloadJson = #"""
        {"blockId":"blk-prec-1","kind":"choice_list","title":"중첩 우선순위",
         "triangulation":{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[]},
         "recommendation":{"optionId":"a","reason":"외부 밀수 추천","evidence":[{"kind":"file_line","path":"src/outer.rs","line":1}]},
         "unverified":[{"text":"외부 밀수 미확인","origin":"host"}],
         "options":[{"id":"a","title":"외부 옵션","pros":[{"text":"외부 밀수 장점","evidence":[{"kind":"file_line","path":"src/outer.rs","line":2}]}]}],
         "content":{"payload":{"options":[{"id":"a","title":"중첩 페이로드 옵션","cons":[{"text":"중첩 근거 없는 단점"}]}]}}}
        """#
        let contentPayloadBlock = try XCTUnwrap(GenUiActivityMapper.block(
            from: AgUiActivityItem(id: "genui:blk-prec-1", activityType: "genui", content: try decodeObj(contentPayloadJson), timestamp: 1),
            agentName: "봇"
        ))
        XCTAssertEqual(contentPayloadBlock.options.map(\.id), ["a"])
        XCTAssertEqual(contentPayloadBlock.options.map(\.title), ["중첩 페이로드 옵션"])
        XCTAssertNil(contentPayloadBlock.decisionEvidence.triangulation)
        XCTAssertNil(contentPayloadBlock.decisionEvidence.recommendation)
        XCTAssertEqual(contentPayloadBlock.decisionEvidence.unverified.map(\.text), ["중첩 근거 없는 단점"])
        XCTAssertEqual(contentPayloadBlock.decisionEvidence.unverified.map(\.code), ["no_evidence"])

        let contentOnlyJson = #"""
        {"blockId":"blk-prec-2","kind":"choice_list","title":"콘텐츠 우선순위",
         "triangulation":{"mode":"auto","outcome":"agree","votes":[]},
         "options":[{"id":"a","title":"외부 옵션"}],
         "content":{"options":[{"id":"a","title":"콘텐츠 옵션","pros":[{"text":"콘텐츠 근거 없는 장점"}]}]}}
        """#
        let contentOnlyBlock = try XCTUnwrap(GenUiActivityMapper.block(
            from: AgUiActivityItem(id: "genui:blk-prec-2", activityType: "genui", content: try decodeObj(contentOnlyJson), timestamp: 1),
            agentName: "봇"
        ))
        XCTAssertEqual(contentOnlyBlock.options.map(\.title), ["콘텐츠 옵션"])
        XCTAssertNil(contentOnlyBlock.decisionEvidence.triangulation)
        XCTAssertEqual(contentOnlyBlock.decisionEvidence.unverified.map(\.text), ["콘텐츠 근거 없는 장점"])

        let contentFallbackJson = #"""
        {"blockId":"blk-prec-4","kind":"choice_list","title":"콘텐츠 빈 옵션 폴백",
         "content":{"options":[],"payload":{"options":[{"id":"opt-a","title":"중첩 폴백 옵션","pros":[{"text":"중첩 폴백 장점","evidence":[{"kind":"file_line","path":"src/b.rs","line":8}]}]}]}}}
        """#
        let contentFallbackBlock = try XCTUnwrap(GenUiActivityMapper.block(
            from: AgUiActivityItem(id: "genui:blk-prec-4", activityType: "genui", content: try decodeObj(contentFallbackJson), timestamp: 1),
            agentName: "봇"
        ))
        XCTAssertEqual(contentFallbackBlock.options.map(\.id), ["opt-a"])
        XCTAssertEqual(contentFallbackBlock.options.map(\.title), ["중첩 폴백 옵션"])
        XCTAssertEqual(contentFallbackBlock.options.first?.claims.pros.map(\.text), ["중첩 폴백 장점"])

        let formSmuggledPayloadJson = #"""
        {"blockId":"blk-form-2","kind":"form","title":"밀수 옵션 폼",
         "payload":{"fields":[{"id":"f1","label":"항목"}],
                    "options":[{"id":"opt-1","title":"밀수 옵션"}],
                    "recommendation":{"optionId":"opt-1","reason":"밀수 옵션 추천","evidence":[{"kind":"file_line","path":"src/form.rs","line":5}]}}}
        """#
        let formSmuggledPayloadBlock = try XCTUnwrap(GenUiActivityMapper.block(
            from: AgUiActivityItem(id: "genui:blk-form-2", activityType: "genui", content: try decodeObj(formSmuggledPayloadJson), timestamp: 1),
            agentName: "봇"
        ))
        XCTAssertTrue(formSmuggledPayloadBlock.options.isEmpty)
        XCTAssertNil(formSmuggledPayloadBlock.decisionEvidence.recommendation)
        XCTAssertEqual(formSmuggledPayloadBlock.decisionEvidence.unverified.first?.code, "option_mismatch")

        let formOuterSmuggledJson = #"""
        {"blockId":"blk-form-3","kind":"form","title":"외부 밀수 옵션 폼",
         "options":[{"id":"smuggled","title":"외부 밀수"}],
         "payload":{"fields":[{"id":"f1","label":"항목"}],
                    "impact":[{"text":"폼 실제 영향","evidence":[{"kind":"file_line","path":"src/form.rs","line":9}]}]}}
        """#
        let formOuterSmuggledBlock = try XCTUnwrap(GenUiActivityMapper.block(
            from: AgUiActivityItem(id: "genui:blk-form-3", activityType: "genui", content: try decodeObj(formOuterSmuggledJson), timestamp: 1),
            agentName: "봇"
        ))
        XCTAssertTrue(formOuterSmuggledBlock.options.isEmpty)
        XCTAssertEqual(formOuterSmuggledBlock.blockClaims.impact.map(\.text), ["폼 실제 영향"])
        XCTAssertTrue(formOuterSmuggledBlock.decisionEvidence.unverified.isEmpty)

        let lineEndCard = try decodeRoomCard(#"""
        {"cardId":"c-line-end","kind":"action_proposal","roomId":"room-1","reason":"lineEnd","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\",\"impact\":[{\"text\":\"유효한 범위\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":10,\"lineEnd\":20}]},{\"text\":\"단일 라인\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":10,\"lineEnd\":null}]},{\"text\":\"문자열 끝줄\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":10,\"lineEnd\":\"bad\"}]},{\"text\":\"소수 끝줄\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":10,\"lineEnd\":12.5}]}]}]",
         "evidenceJson":"{}"}
        """#)
        XCTAssertEqual(lineEndCard.options[0].claims.impact.map(\.text), ["유효한 범위", "단일 라인"])
        XCTAssertEqual(lineEndCard.decisionEvidence.unverified.map(\.text), ["문자열 끝줄", "소수 끝줄"])
        XCTAssertEqual(lineEndCard.decisionEvidence.unverified.map(\.code), ["invalid_evidence", "invalid_evidence"])
    }

    private func conversationRefFixture(_ name: String) throws -> [String: JsonValue] {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/decision-cards/conversation-ref/\(name)")
        return try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: url))
    }

    private func storedConversationBlock(claimText: String, evidence: [JsonValue], unverified: [JsonValue] = []) throws -> GenUiBlock {
        let content: [String: JsonValue] = [
            "blockId": .string("blk-conv"), "kind": .string("choice_list"), "title": .string("대화 근거"), "status": .string("open"),
            "options": .array([
                .object([
                    "id": .string("a"), "title": .string("안 A"),
                    "impact": .array([.object(["text": .string(claimText), "evidence": .array(evidence)])])
                ]),
                .object(["id": .string("b"), "title": .string("안 B")])
            ]),
            "unverified": .array(unverified)
        ]
        return try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-conv", activityType: "genui", content: content, timestamp: 1), agentName: "봇"))
    }

    func testConversationRefStoredRulesAndChipFixture() throws {
        let fixture = try conversationRefFixture("03-stored-evidence-chips.json")
        let cases = try XCTUnwrap(fixture["cases"]?.arrayValue)
        XCTAssertEqual(cases.count, 24)
        for entry in cases {
            let obj = try XCTUnwrap(entry.objectValue)
            let id = obj["id"]?.stringValue ?? "?"
            let evidence = try XCTUnwrap(obj["evidence"])
            let expected = try XCTUnwrap(obj["expected"]?.objectValue)
            let block = try storedConversationBlock(claimText: "사용자 제약을 지킨다", evidence: [evidence])
            let pres = DecisionCardPresentation(block: block)
            let kept = pres.optionClaimsById["a"]?.impact.first
            if expected["valid"]?.boolValue == true {
                let item = try XCTUnwrap(kept?.evidence.first, id)
                let chip = try XCTUnwrap(expected["chip"]?.objectValue, id)
                XCTAssertEqual(item.chipLabelKo, chip["label"]?.stringValue, id)
                XCTAssertEqual(Array(item.formattedPrimaryText.unicodeScalars), Array((chip["primary"]?.stringValue ?? "").unicodeScalars), id)
                XCTAssertEqual(item.formattedSecondaryText, chip["secondary"]?.stringValue, id)
                XCTAssertTrue(pres.unverifiedItems.isEmpty, id)
            } else {
                XCTAssertNil(kept, id)
                XCTAssertEqual(pres.unverifiedItems.map(\.codeNote), ["(근거 형식 오류)"], id)
            }
        }
    }
}
