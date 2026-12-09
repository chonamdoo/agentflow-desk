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

    func testGenUiChoiceListMapsAndProjectsAllEvidenceFieldsAndTriangulation() throws {
        let rawJson = #"""
        {"blockId":"blk-dc1","kind":"choice_list","title":"배포 전략 선택","status":"open","options":[
          {"id":"opt-a","title":"점진 배포","subtitle":"카나리 10%","selected":false,
            "impact":[{"text":"라우팅 검증 함수 한 곳만 변경","evidence":[{"kind":"file_line","path":"server-rs/crates/af-desk-server/src/agy_routing.rs","line":619,"lineEnd":721,"note":"검증 경로"}]}],
            "pros":[{"text":"기존 테스트 통과","evidence":[
              {"kind":"command_output","command":"cargo test -p desk-protocol","output":"l1\nl2\nl3\nl4\nl5\nl6\nl7"},
              {"kind":"measured_value","metric":"MAX_REQUEST_BODY_BYTES","value":"64 KiB","note":"agy_routing.rs:48"}
            ]}],
            "cons":[
              {"text":"릴리스 문서 갱신 필요","evidence":[{"kind":"link","url":"https://example.com/docs/rollout","title":"롤아웃 절차"}]},
              {"text":"근거 없는 추정 단점"}
            ]},
          {"id":"opt-b","title":"일괄 배포","subtitle":"전체 전환","selected":false}
        ],
        "recommendation":{"optionId":"opt-a","reason":"변경 범위가 작음","evidence":[{"kind":"file_line","path":"server-rs/crates/af-desk-server/src/agy_routing.rs","line":619}]},
        "unverified":[{"text":"실기기 지연 미측정","optionId":"opt-a","field":"impact","origin":"agent"}],
        "unverifiedOverflow":2,
        "triangulation":{"mode":"auto","independence":"cross_provider","votes":[
          {"source":"proposer","optionId":"opt-a","reason":"범위 좁음","evidenceRefs":["server-rs/crates/af-desk-server/src/agy_routing.rs:619"]},
          {"source":"provider:secondary","optionId":"opt-a","reason":"롤백 경로 확인","evidenceRefs":["server-rs/crates/af-desk-server/src/agy_routing.rs:619"]}
        ],"outcome":"agree","evidenceCheck":{"verified":["server-rs/crates/af-desk-server/src/agy_routing.rs:619"],"failed":[]}}}
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-dc1", activityType: "genui", content: try decodeObj(rawJson), timestamp: 1), agentName: "리서치 봇"))
        XCTAssertEqual(GenUiGateEvaluator.evaluate(block), .allowed(.choiceList))
        XCTAssertEqual(block.options[0].claims.cons.count, 1)
        let pres = DecisionCardPresentation(block: block)
        XCTAssertFalse(pres.isEmpty)
        XCTAssertEqual(pres.evidenceNotice, "에이전트 제시 근거 · 호스트는 형식과 원본 존재만 확인")
        let rec = try XCTUnwrap(pres.recommendation)
        XCTAssertEqual(rec.optionId, "opt-a"); XCTAssertEqual(rec.optionLabel, "점진 배포"); XCTAssertEqual(rec.reason, "변경 범위가 작음")
        XCTAssertEqual(rec.evidence.first?.formattedPrimaryText, "server-rs/crates/af-desk-server/src/agy_routing.rs:619")
        let optA = try XCTUnwrap(pres.optionClaimsById["opt-a"])
        XCTAssertEqual(optA.impact.first?.evidence.first?.chipLabelKo, "파일")
        XCTAssertEqual(optA.impact.first?.evidence.first?.formattedPrimaryText, "server-rs/crates/af-desk-server/src/agy_routing.rs:619-721")
        XCTAssertEqual(optA.impact.first?.evidence.first?.formattedSecondaryText, "검증 경로")
        let prosEv = optA.pros.first?.evidence ?? []
        XCTAssertEqual(prosEv.map(\.chipLabelKo), ["명령", "실측"])
        XCTAssertTrue(prosEv[0].formattedPrimaryText.hasPrefix("$ cargo test -p desk-protocol\nl1\n") && prosEv[0].formattedPrimaryText.hasSuffix("\n…"))
        XCTAssertEqual(prosEv[1].formattedPrimaryText, "MAX_REQUEST_BODY_BYTES = 64 KiB")
        let consEv = try XCTUnwrap(optA.cons.first?.evidence.first)
        XCTAssertEqual(consEv.chipLabelKo, "링크"); XCTAssertEqual(consEv.formattedSecondaryText, "롤아웃 절차")
        XCTAssertEqual(consEv.safeExternalURL, URL(string: "https://example.com/docs/rollout"))
        XCTAssertEqual(pres.unverifiedItems.map(\.text), ["실기기 지연 미측정", "근거 없는 추정 단점"])
        XCTAssertEqual(pres.unverifiedItems.map(\.contextChip), ["점진 배포 · 영향 범위", "점진 배포 · 단점"])
        XCTAssertEqual(pres.unverifiedOverflowText, "외 2건")
        let tri = try XCTUnwrap(pres.triangulation)
        XCTAssertEqual(tri.outcome, .agree); XCTAssertEqual(tri.outcomeLabel, "합의")
        XCTAssertEqual(tri.independenceLabel, "교차 프로바이더 확인"); XCTAssertTrue(tri.isAgreement)
        XCTAssertEqual(tri.verifiedCount, 1); XCTAssertEqual(tri.failedCount, 0)
    }

    func testGenUiFormMapsBlockLevelClaimsFromNestedPayload() throws {
        let rawJson = #"""
        {"blockId":"blk-form-1","kind":"form","title":"설정 입력","payload":{
          "fields":[{"id":"branch","label":"브랜치","value":"feat/dc","required":true}],
          "impact":[{"text":"새 브랜치만 생성","evidence":[{"kind":"file_line","path":"docs/spec.md","line":12}]}],
          "unverified":[{"text":"CI 시간 미측정","field":"impact"}]
        }}
        """#
        let block = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-form-1", activityType: "genui", content: try decodeObj(rawJson), timestamp: 1), agentName: "코딩 봇"))
        let pres = DecisionCardPresentation(block: block)
        XCTAssertEqual(GenUiGateEvaluator.evaluate(block), .allowed(.form))
        XCTAssertEqual(pres.blockClaims?.impact.first?.evidence.first?.formattedPrimaryText, "docs/spec.md:12")
        XCTAssertEqual(pres.unverifiedItems.first?.contextChip, "영향 범위")
    }

    func testRoomOwnerCardEmptyEnvelopeVsLegacyNullAndTriangulationOutcomes() throws {
        let legacyCard = try decodeRoomCard(#"""
        {"cardId":"c-legacy","kind":"action_proposal","roomId":"room-1","reason":"구형","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":null}
        """#)
        XCTAssertEqual(legacyCard.evidenceState, .legacy)
        XCTAssertTrue(DecisionCardPresentation(roomCard: legacyCard).isEmpty)

        let missingCard = try decodeRoomCard(#"""
        {"cardId":"c-empty","kind":"action_proposal","roomId":"room-1","reason":"근거 없음","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidenceJson":"{}"}
        """#)
        XCTAssertEqual(missingCard.evidenceState, .missingEvidence)
        XCTAssertEqual(DecisionCardPresentation(roomCard: missingCard).allVisibleTexts, ["근거 미제시"])

        let splitCard = try decodeRoomCard(#"""
        {"cardId":"c-split","kind":"action_proposal","roomId":"room-1","reason":"의견 갈림","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"코딩\",\"impact\":[{\"text\":\"범위 한정\",\"evidence\":[{\"kind\":\"file_line\",\"path\":\"src/a.rs\",\"line\":10}]}]},{\"optionId\":\"opt-2\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]",
         "evidenceJson":"{\"recommendation\":{\"optionId\":\"opt-1\",\"reason\":\"즉시 구현\",\"evidence\":[{\"kind\":\"measured_value\",\"metric\":\"diff\",\"value\":\"40L\"}]},\"unverified\":[{\"text\":\"형식 오류\",\"optionId\":\"opt-1\",\"field\":\"pros\",\"origin\":\"host\",\"code\":\"invalid_evidence\"},{\"text\":\"구조 제외\",\"origin\":\"host\",\"code\":\"evidence_rejected\"}],\"triangulation\":{\"mode\":\"manual\",\"independence\":\"same_provider\",\"outcome\":\"split\",\"votes\":[{\"source\":\"proposer\",\"optionId\":\"opt-1\",\"reason\":\"빠름\",\"evidenceRefs\":[\"src/shared.rs:1\",\"src/only_a.rs:10\"]},{\"source\":\"paraphrase\",\"optionId\":\"opt-2\",\"reason\":\"선조사\",\"evidenceRefs\":[\"src/shared.rs:1\",\"src/only_b.rs:20\"]}],\"evidenceCheck\":{\"verified\":[\"src/a.rs:10\"],\"failed\":[\"src/missing.rs:99\"]}}}"}
        """#)
        XCTAssertEqual(splitCard.evidenceState, .present)
        let splitPres = DecisionCardPresentation(roomCard: splitCard)
        let splitTri = try XCTUnwrap(splitPres.triangulation)
        XCTAssertEqual(splitTri.outcome, .split); XCTAssertEqual(splitTri.outcomeLabel, "갈림")
        XCTAssertEqual(splitTri.independenceLabel, "같은 프로바이더 확인"); XCTAssertFalse(splitTri.isAgreement)
        XCTAssertEqual(splitTri.splitHighlightedOptionIds, Set(["opt-1", "opt-2"]))
        XCTAssertEqual(splitTri.splitDifferingEvidenceRefs, ["src/only_a.rs:10", "src/only_b.rs:20"])
        XCTAssertEqual(splitTri.verifiedCount, 1); XCTAssertEqual(splitTri.failedCount, 1)
        XCTAssertEqual(splitPres.unverifiedItems.compactMap(\.codeNote), ["(근거 형식 오류)", "(근거 구조 오류로 전체 제외)"])

        let abstainCard = try decodeRoomCard(#"""
        {"cardId":"c-abstain","kind":"action_proposal","roomId":"room-1","reason":"시간 초과","status":"pending",
         "optionsJson":"[{\"optionId\":\"opt-1\",\"actionKind\":\"start_coding_new_branch\",\"label\":\"코딩\"}]",
         "evidenceJson":"{\"triangulation\":{\"mode\":\"auto\",\"independence\":\"same_provider\",\"outcome\":\"abstain\",\"votes\":[],\"evidenceCheck\":{\"verified\":[],\"failed\":[]}}}"}
        """#)
        let abstainPres = DecisionCardPresentation(roomCard: abstainCard)
        let abstainTri = try XCTUnwrap(abstainPres.triangulation)
        XCTAssertEqual(abstainTri.outcome, .abstain); XCTAssertEqual(abstainTri.outcomeLabel, "교차 확인 실패")
        XCTAssertEqual(abstainTri.independenceLabel, "같은 프로바이더 확인"); XCTAssertFalse(abstainTri.isAgreement)
        XCTAssertFalse(abstainPres.allVisibleTexts.contains { $0.contains("합의") })
    }

    func testForbiddenWordingNeverAppearsAcrossAllDecisionStates() {
        var collected = DecisionCardCopy.allStaticLabels
        for outcome in DecisionTriangulationOutcome.allCases {
            for independence in DecisionTriangulationIndependence.allCases {
                let card = RoomOwnerCard(
                    cardId: "c-\(outcome.rawValue)-\(independence.rawValue)", kind: .actionProposal,
                    options: [RoomOwnerCardOption(
                        optionId: "a", actionKind: .startCodingNewBranch, label: "A",
                        claims: DecisionOptionClaims(
                            impact: [DecisionEvidenceClaim(text: "영향", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.rs", line: 1)])],
                            pros: [DecisionEvidenceClaim(text: "장점", evidence: [DecisionEvidenceItem(kind: "measured_value", metric: "ms", value: "10")])],
                            cons: [DecisionEvidenceClaim(text: "단점", evidence: [DecisionEvidenceItem(kind: "link", url: "https://example.com/a", title: "문서")])]
                        )
                    )],
                    evidenceJson: "{}",
                    decisionEvidence: DecisionCardEvidence(
                        recommendation: DecisionRecommendation(optionId: "a", reason: "관측 결과", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.rs", line: 1)]),
                        unverified: [DecisionUnverifiedItem(text: "미확인", optionId: "a", field: "cons", origin: "host", code: "no_evidence")],
                        unverifiedOverflow: 1,
                        triangulation: DecisionCardTriangulation(
                            mode: .auto, independence: independence,
                            votes: [
                                DecisionTriangulationVote(source: "proposer", optionId: "a", reason: "근거 1", evidenceRefs: ["src/a.rs:1"]),
                                DecisionTriangulationVote(source: "provider:alt", optionId: "b", reason: "근거 2", evidenceRefs: ["src/b.rs:2"])
                            ],
                            outcome: outcome,
                            evidenceCheck: DecisionTriangulationEvidenceCheck(verified: ["src/a.rs:1"], failed: ["src/b.rs:2"])
                        )
                    ),
                    evidenceState: .present
                )
                collected.append(contentsOf: DecisionCardPresentation(roomCard: card).allVisibleTexts)
            }
        }
        XCTAssertFalse(collected.isEmpty)
        for text in collected {
            XCTAssertFalse(text.contains("확신"), "Forbidden word leaked: \(text)")
            XCTAssertFalse(text.contains("정답"), "Forbidden word leaked: \(text)")
        }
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

    @MainActor
    func testSwiftUiDecisionViewsInstantiateAndMeasureInLightAndDarkSchemes() {
        let block = GenUiBlock(
            id: "blk-ui", rawKind: GenUiAllowedKind.choiceList.rawValue, agentName: "리서치 봇", title: "대안 비교",
            options: [
                GenUiOption(id: "opt-1", title: "대안 A", subtitle: "안전", claims: DecisionOptionClaims(
                    impact: [DecisionEvidenceClaim(text: "영향 1", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.swift", line: 10)])],
                    pros: [DecisionEvidenceClaim(text: "장점 1", evidence: [DecisionEvidenceItem(kind: "measured_value", metric: "diff", value: "20L")])],
                    cons: [DecisionEvidenceClaim(text: "단점 1", evidence: [DecisionEvidenceItem(kind: "link", url: "https://example.com/spec", title: "명세")])]
                )),
                GenUiOption(id: "opt-2", title: "대안 B", subtitle: "빠름")
            ],
            plainTextFallback: "대안 비교",
            decisionEvidence: DecisionCardEvidence(
                recommendation: DecisionRecommendation(optionId: "opt-1", reason: "범위가 작음", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.swift", line: 10)]),
                unverified: [DecisionUnverifiedItem(text: "부하 미측정", optionId: "opt-1", field: "cons", origin: "agent")],
                unverifiedOverflow: 1,
                triangulation: DecisionCardTriangulation(
                    mode: .auto, independence: .sameProvider,
                    votes: [
                        DecisionTriangulationVote(source: "proposer", optionId: "opt-1", reason: "안전", evidenceRefs: ["src/a.swift:10"]),
                        DecisionTriangulationVote(source: "paraphrase", optionId: "opt-2", reason: "속도", evidenceRefs: ["src/b.swift:20"])
                    ],
                    outcome: .split, evidenceCheck: DecisionTriangulationEvidenceCheck(verified: ["src/a.swift:10"], failed: [])
                )
            )
        )
        let pres = DecisionCardPresentation(block: block)
        let longForm = GenUiBlock(
            id: "blk-long-form", rawKind: GenUiAllowedKind.form.rawValue, agentName: "코딩 봇", title: "장문 폼",
            fields: (1...4).map { GenUiField(id: "f\($0)", label: "필드 \($0)", value: "") },
            plainTextFallback: "장문 폼",
            blockClaims: DecisionOptionClaims(impact: [DecisionEvidenceClaim(text: "4개 필드 영향", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/f.swift", line: 3)])]),
            decisionEvidence: DecisionCardEvidence(unverified: [DecisionUnverifiedItem(text: "장문 미확인", field: "impact")])
        )
        let readOnlyEntries = [DecisionReadOnlyOptionEntry(id: "opt-1", label: "새 브랜치로 코딩 시작", claims: block.options[0].claims)]
        XCTAssertGreaterThan(longForm.fields.count, GenUiFrameView.inlineFieldLimit)
        XCTAssertFalse(DecisionCardPresentation(block: longForm).isEmpty)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            let root = VStack {
                GenUiFrameView(block: block)
                GenUiFrameView(block: longForm)
                DecisionCardHeaderSectionsView(presentation: pres)
                DecisionReadOnlyOptionClaimsListView(entries: readOnlyEntries, recommendedOptionId: "opt-1", splitOptionIds: ["opt-1"])
                DecisionUnverifiedSectionView(items: pres.unverifiedItems, overflowText: pres.unverifiedOverflowText)
            }.environment(\.colorScheme, scheme)
            #if canImport(AppKit)
            let host = NSHostingView(rootView: root.frame(width: 320))
            host.layoutSubtreeIfNeeded()
            XCTAssertGreaterThan(host.fittingSize.height, 0)
            #else
            XCTAssertNotNil(root)
            #endif
        }
    }

    func testRoundOneHardeningDuplicateIdsOverflowContainerAlignmentCanonicalWireAndWireShapes() throws {
        let dupBlock = GenUiBlock(
            id: "blk-dup", rawKind: GenUiAllowedKind.choiceList.rawValue, agentName: "봇", title: "중복 ID",
            options: [
                GenUiOption(id: "dup", title: "첫째", subtitle: "", claims: DecisionOptionClaims(pros: [DecisionEvidenceClaim(text: "p1", evidence: [DecisionEvidenceItem(kind: "file_line", path: "a.rs", line: 1)])])),
                GenUiOption(id: "dup", title: "둘째", subtitle: "", claims: DecisionOptionClaims(pros: [DecisionEvidenceClaim(text: "p2", evidence: [DecisionEvidenceItem(kind: "file_line", path: "b.rs", line: 2)])]))
            ], plainTextFallback: "중복"
        )
        let dupBlockPres = DecisionCardPresentation(block: dupBlock)
        XCTAssertEqual(dupBlockPres.optionClaimsById["dup"]?.pros.first?.text, "p1")

        let dupRoom = RoomOwnerCard(
            cardId: "c-dup", kind: .actionProposal, status: .committed,
            options: [
                RoomOwnerCardOption(optionId: "dup", actionKind: .startCodingNewBranch, label: "A", claims: DecisionOptionClaims(cons: [DecisionEvidenceClaim(text: "반대 근거", evidence: [DecisionEvidenceItem(kind: "file_line", path: "c.rs", line: 3)])])),
                RoomOwnerCardOption(optionId: "dup", actionKind: .saveResearchArtifact, label: "B")
            ],
            evidenceJson: "{}", evidenceState: .present
        )
        XCTAssertEqual(DecisionCardPresentation(roomCard: dupRoom).optionClaimsById["dup"]?.cons.first?.text, "반대 근거")

        let overflowNorm = DecisionEvidenceValidator.normalizeStoredDecision(
            optionEntries: [], blockClaims: DecisionOptionClaims(),
            rawEvidence: DecisionCardEvidence(
                unverified: (1...26).map { DecisionUnverifiedItem(text: "u\($0)") },
                unverifiedOverflow: Int.max
            )
        )
        XCTAssertEqual(overflowNorm.evidence.unverified.count, 24)
        XCTAssertEqual(overflowNorm.evidence.unverifiedOverflow, Int.max)

        let nestedPayloadJson = #"""
        {"blockId":"blk-nested","kind":"choice_list","title":"중첩","options":[],"payload":{
          "options":[{"id":" opt-a ","title":"A","pros":[{"text":"근거 있음","evidence":[{"kind":"file_line","path":"src/a.rs","line":5}]}]}],
          "recommendation":{"optionId":"opt-a","reason":"페이로드 추천","evidence":[{"kind":"file_line","path":"src/a.rs","line":5}]},
          "triangulation":{"mode":"auto","independence":"cross_provider","outcome":"agree","votes":[]}
        }}
        """#
        let nestedBlock = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-nested", activityType: "genui", content: try decodeObj(nestedPayloadJson), timestamp: 1), agentName: "봇"))
        XCTAssertEqual(nestedBlock.options.first?.id, "opt-a")
        XCTAssertEqual(nestedBlock.decisionEvidence.recommendation?.optionId, "opt-a")
        XCTAssertEqual(nestedBlock.decisionEvidence.triangulation?.outcome, .agree)

        XCTAssertNil(DecisionTriangulationOutcome(wireValue: " AGREE "))
        XCTAssertNil(DecisionTriangulationOutcome(wireValue: "AGREE"))
        XCTAssertNil(DecisionTriangulationIndependence(wireValue: "CROSS_PROVIDER"))
        XCTAssertNil(DecisionTriangulationMode(wireValue: "AUTO"))
        XCTAssertNil(DecisionEvidenceKind(wireValue: "FILE_LINE"))

        let noNoteUnknown = DecisionEvidenceItem(kind: "future\u{202E}_kind", note: nil)
        XCTAssertEqual(noNoteUnknown.chipLabelKo, "future_kind")
        XCTAssertEqual(noNoteUnknown.formattedPrimaryText, "")
        let cleanVote = DecisionTriangulationVote(source: "provider:alt\u{202E}", optionId: "x\u{202E}", evidenceRefs: ["src/a.rs:1\u{202E}"])
        XCTAssertEqual(cleanVote.sourceLabelKo, "alt 확인")

        let snakeRoom = try decodeRoomCard(#"""
        {"cardId":"c-snake","kind":"action_proposal","roomId":"room-1","reason":"snake","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]","evidence_json":"{}"}
        """#)
        XCTAssertEqual(snakeRoom.evidenceState, .missingEvidence)
        let objRoom = try decodeRoomCard(#"""
        {"cardId":"c-obj","kind":"action_proposal","roomId":"room-1","reason":"obj","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\"}]",
         "evidenceJson":{"unverified":[{"text":"객체 형태","origin":"agent"}]}}
        """#)
        XCTAssertEqual(objRoom.evidenceState, .present)
        XCTAssertEqual(objRoom.decisionEvidence.unverified.first?.text, "객체 형태")

        let formRecJson = #"""
        {"blockId":"blk-q2a","kind":"form","title":"Q2A","fields":[{"id":"f1","label":"항목"}],
         "recommendation":{"optionId":"opt-1","reason":"옵션 없는 폼 추천","evidence":[{"kind":"file_line","path":"src/a.rs","line":1}]}}
        """#
        let formRecBlock = try XCTUnwrap(GenUiActivityMapper.block(from: AgUiActivityItem(id: "genui:blk-q2a", activityType: "genui", content: try decodeObj(formRecJson), timestamp: 1), agentName: "봇"))
        XCTAssertNil(formRecBlock.decisionEvidence.recommendation)
        XCTAssertEqual(formRecBlock.decisionEvidence.unverified.first?.code, "option_mismatch")
        XCTAssertEqual(DecisionCardPresentation(block: formRecBlock).unverifiedItems.first?.codeNote, "(추천 대상 옵션 없음)")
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

    func testCoreGenuiBlocksFixtureShowsGroundingCodesUnderUnverified() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json")
        let fixture = try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: url))
        let genuiBlocks = try XCTUnwrap(fixture["expected"]?.objectValue?["genuiBlocks"])

        let json = try XCTUnwrap(String(data: JSONEncoder().encode(genuiBlocks), encoding: .utf8))
        let blocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: json, agentName: "봇")
        let coreBlock = try XCTUnwrap(blocks.first)
        let block = coreBlock.block
        XCTAssertEqual(blocks.count, 1)
        XCTAssertEqual(coreBlock.fenceIndex, 0)
        XCTAssertEqual(block.options.map(\.id), ["a", "b"])
        XCTAssertEqual(block.decisionEvidence.unverified.map(\.code), ["file_not_found", "line_out_of_range"])

        let texts = DecisionCardPresentation(block: block).allVisibleTexts
        let header = try XCTUnwrap(texts.firstIndex(of: "[미확인]"))
        let missing = try XCTUnwrap(texts.firstIndex(of: "(파일 없음)"))
        let outOfRange = try XCTUnwrap(texts.firstIndex(of: "(줄 범위 밖)"))
        XCTAssertLessThan(header, missing)
        XCTAssertLessThan(missing, outOfRange)
        XCTAssertTrue(texts.contains("없는 파일 근거"))
        XCTAssertTrue(texts.contains("줄 초과 근거"))
    }

    func testFixtureAssistantTextStripsReplacedFenceAndKeepsSurroundingText() throws {
        var url = URL(fileURLWithPath: #filePath)
        for _ in 0..<7 { url.deleteLastPathComponent() }
        url.appendPathComponent("design/fixtures/decision-cards/core-a2ui/01-grounding-choice-list.json")
        let fixture = try JSONDecoder().decode([String: JsonValue].self, from: Data(contentsOf: url))
        let text = try XCTUnwrap(fixture["assistantText"]?.stringValue)

        XCTAssertEqual(
            MarkdownBlockParser.splitting(text, replacingA2UiFences: [0]),
            [.text("두 안 중 하나를 골라 주세요."), .fence(0)]
        )
        let untouched = MarkdownBlockParser.splitting(text, replacingA2UiFences: [])
        XCTAssertEqual(untouched.count, 1)
        guard case .text(let raw) = untouched[0] else { return XCTFail("expected text") }
        XCTAssertTrue(raw.contains("```a2ui"))

        let mixed = "앞\n```swift\nlet a = 1\n```\n중간\n```a2ui\n{}\n```\n```a2ui\n{}\n```\n뒤"
        XCTAssertEqual(
            MarkdownBlockParser.splitting(mixed, replacingA2UiFences: [1]),
            [.text("앞\n```swift\nlet a = 1\n```\n중간\n```a2ui\n{}\n```"), .fence(1), .text("뒤")]
        )
    }

    func testGenuiFenceCountsTowardFenceIndexCaseInsensitively() {
        let text = "앞\n```GenUI\n{}\n```\n중간\n```a2ui\n{}\n```\n뒤"
        XCTAssertEqual(
            MarkdownBlockParser.splitting(text, replacingA2UiFences: [1]),
            [.text("앞\n```GenUI\n{}\n```\n중간"), .fence(1), .text("뒤")]
        )
        XCTAssertEqual(
            MarkdownBlockParser.splitting(text, replacingA2UiFences: [0]),
            [.text("앞"), .fence(0), .text("중간\n```a2ui\n{}\n```\n뒤")]
        )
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

    func testConversationRefFixtureChipsMatchExpectedStoredChips() throws {
        let cases = try XCTUnwrap(conversationRefFixture("01-quote-verification.json")["cases"]?.arrayValue)
        var checked = 0
        for entry in cases {
            guard let obj = entry.objectValue, let expected = obj["expected"]?.objectValue,
                  let chips = expected["chips"]?.arrayValue?.compactMap(\.stringValue),
                  let evidence = expected["evidence"]?.arrayValue else { continue }
            let id = obj["id"]?.stringValue ?? "?"
            let claimText = try XCTUnwrap(obj["card"]?.objectValue?["options"]?.arrayValue?.first?.objectValue?["impact"]?.arrayValue?.first?.objectValue?["text"]?.stringValue, id)
            let unverified = expected["unverified"]?.arrayValue ?? []
            let block = try storedConversationBlock(claimText: claimText, evidence: evidence, unverified: unverified)
            let pres = DecisionCardPresentation(block: block)
            let kept = try XCTUnwrap(pres.optionClaimsById["a"]?.impact.first, id)
            XCTAssertEqual(kept.text, claimText, id)
            XCTAssertEqual(kept.evidence.map { Array($0.formattedPrimaryText.unicodeScalars) }, chips.map { Array($0.unicodeScalars) }, id)
            XCTAssertEqual(kept.evidence.map(\.chipLabelKo), Array(repeating: "대화", count: chips.count), id)
            XCTAssertEqual(kept.evidence.map(\.messageId), evidence.map { $0.objectValue?["messageId"]?.stringValue }, id)
            XCTAssertTrue(kept.evidence.allSatisfy { $0.quote?.isEmpty == false }, id)
            checked += 1
        }
        XCTAssertEqual(checked, 14)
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

    func testConversationRefUnverifiedCodeSuffixFixture() throws {
        let fixture = try conversationRefFixture("03-stored-evidence-chips.json")
        let labels = try XCTUnwrap(fixture["unverifiedLabels"]?.objectValue)
        XCTAssertEqual(labels["quote_not_found"]?.stringValue, DecisionCardCopy.quoteNotFoundCodeNote)
        XCTAssertEqual(labels["invalid_evidence"]?.stringValue, DecisionCardCopy.invalidEvidenceCodeNote)
        XCTAssertEqual(labels["file_not_found"]?.stringValue, DecisionCardCopy.fileNotFoundCodeNote)
        XCTAssertEqual(labels["line_out_of_range"]?.stringValue, DecisionCardCopy.lineOutOfRangeCodeNote)
        XCTAssertEqual(labels.count, 4)
        XCTAssertTrue(DecisionCardCopy.allStaticLabels.contains(DecisionCardCopy.quoteNotFoundCodeNote))
        let cases = try XCTUnwrap(fixture["unverifiedCases"]?.arrayValue)
        XCTAssertEqual(cases.count, 4)
        for entry in cases {
            let obj = try XCTUnwrap(entry.objectValue)
            let id = obj["id"]?.stringValue ?? "?"
            let item = try XCTUnwrap(obj["item"])
            let block = try storedConversationBlock(claimText: "근거 있는 주장", evidence: [.object(["kind": .string("conversation_ref"), "quote": .string("무중단")])], unverified: [item])
            let shown = try XCTUnwrap(DecisionCardPresentation(block: block).unverifiedItems.first, id)
            let composed = shown.text + (shown.codeNote.map { " " + $0 } ?? "")
            XCTAssertEqual(composed, obj["expectedText"]?.stringValue, id)
        }
    }

    func testConversationChipTruncatesByUnicodeScalarsNotGraphemes() {
        let quote = String(repeating: "e\u{0301}", count: 50)
        XCTAssertEqual(quote.count, 50)
        XCTAssertEqual(quote.unicodeScalars.count, 100)
        let chip = DecisionEvidenceItem(kind: "conversation_ref", quote: quote).formattedPrimaryText
        XCTAssertEqual(Array(chip.unicodeScalars), Array(("“" + String(String.UnicodeScalarView(quote.unicodeScalars.prefix(79))) + "…”").unicodeScalars))
    }

    func testConversationChipSanitizesAndStoredRuleUsesUnicodeWhitespace() {
        let messy = DecisionEvidenceItem(kind: "conversation_ref", quote: "\u{3000}앞\n뒤\u{202E}끝\u{3000}")
        XCTAssertEqual(messy.formattedPrimaryText, "“앞뒤끝”")
        XCTAssertFalse(DecisionEvidenceValidator.isValidStoredEvidenceItem(DecisionEvidenceItem(kind: "conversation_ref", quote: "\u{3000}\u{00A0}\u{2003}")))
        XCTAssertTrue(DecisionEvidenceValidator.isValidStoredEvidenceItem(DecisionEvidenceItem(kind: "conversation_ref", quote: "네")))
        for hidden in ["\u{200B}", "\u{FEFF}", "\u{7}", "\u{202E}"] {
            XCTAssertFalse(DecisionEvidenceValidator.isValidStoredEvidenceItem(DecisionEvidenceItem(kind: "conversation_ref", quote: hidden)), hidden.debugDescription)
        }
        XCTAssertEqual(DecisionEvidenceItem(kind: "conversation_ref", quote: "a\u{202E}b").formattedPrimaryText, "“ab”")
    }

    func testRoomOwnerCardCarriesConversationRefEvidenceAndInvalidQuoteFallsToUnverified() throws {
        let card = try decodeRoomCard(#"""
        {"cardId":"c-conv","kind":"action_proposal","roomId":"room-1","reason":"대화 근거","status":"pending",
         "optionsJson":"[{\"optionId\":\"o1\",\"actionKind\":\"save_research_artifact\",\"label\":\"저장\",\"impact\":[{\"text\":\"제약 준수\",\"evidence\":[{\"kind\":\"conversation_ref\",\"messageId\":\"m1\",\"quote\":\"무중단으로 해 주세요\",\"note\":\"소유자 제약\"}]},{\"text\":\"빈 인용\",\"evidence\":[{\"kind\":\"conversation_ref\",\"quote\":\"  \"}]}]}]",
         "evidenceJson":"{}"}
        """#)
        let impact = card.options[0].claims.impact
        XCTAssertEqual(impact.map(\.text), ["제약 준수"])
        let item = try XCTUnwrap(impact.first?.evidence.first)
        XCTAssertEqual(item.messageId, "m1")
        XCTAssertEqual(item.chipLabelKo, "대화")
        XCTAssertEqual(item.formattedPrimaryText, "“무중단으로 해 주세요”")
        XCTAssertEqual(item.formattedSecondaryText, "소유자 제약")
        XCTAssertEqual(card.decisionEvidence.unverified.map(\.text), ["빈 인용"])
        XCTAssertEqual(card.decisionEvidence.unverified.map(\.code), ["invalid_evidence"])
    }

    func testTriangulationVoteRefDisplayAndDedupFixture() throws {
        let fixture = try conversationRefFixture("03-stored-evidence-chips.json")
        let refCases = try XCTUnwrap(fixture["voteRefCases"]?.arrayValue, "fixture 03 lacks voteRefCases")
        let dedupCases = try XCTUnwrap(fixture["voteRefDedupCases"]?.arrayValue, "fixture 03 lacks voteRefDedupCases")
        XCTAssertFalse(refCases.isEmpty)
        XCTAssertFalse(dedupCases.isEmpty)
        for entry in refCases {
            let obj = try XCTUnwrap(entry.objectValue)
            let id = obj["id"]?.stringValue ?? "?"
            XCTAssertEqual(DecisionCardTriangulation.displayEvidenceRef(try XCTUnwrap(obj["ref"]?.stringValue, id)), obj["display"]?.stringValue, id)
        }
        for entry in dedupCases {
            let obj = try XCTUnwrap(entry.objectValue)
            let id = obj["id"]?.stringValue ?? "?"
            let refs = try XCTUnwrap(obj["refs"]?.arrayValue, id).compactMap(\.stringValue)
            let tri = DecisionCardTriangulation(mode: .auto, independence: nil, votes: [
                DecisionTriangulationVote(source: "proposer", optionId: "a", evidenceRefs: refs),
                DecisionTriangulationVote(source: "paraphrase", optionId: "b", evidenceRefs: [])
            ], outcome: .split, evidenceCheck: DecisionTriangulationEvidenceCheck())
            XCTAssertEqual(tri.splitDifferingEvidenceRefs, try XCTUnwrap(obj["display"]?.arrayValue, id).compactMap(\.stringValue), id)
        }
    }

    func testConversationRefsWithSameDisplayLabelAreNotFlaggedAsDiffering() {
        let tri = DecisionCardTriangulation(mode: .auto, independence: nil, votes: [
            DecisionTriangulationVote(source: "proposer", optionId: "a", evidenceRefs: ["conv:verified:a", "src/x.rs:1"]),
            DecisionTriangulationVote(source: "paraphrase", optionId: "b", evidenceRefs: ["conv:verified:b"])
        ], outcome: .split, evidenceCheck: DecisionTriangulationEvidenceCheck())
        XCTAssertEqual(tri.splitDifferingEvidenceRefs, ["src/x.rs:1"])
    }
}
