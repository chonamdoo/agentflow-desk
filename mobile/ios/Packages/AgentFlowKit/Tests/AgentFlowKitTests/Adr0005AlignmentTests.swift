import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class Adr0005AlignmentTests: XCTestCase {
    private let forbiddenInternalJargonPatterns: [String] = [
        #"\borchestrator\b"#,
        #"오케스트레이터"#,
        #"\bpm\b"#,
        #"\baf\s+abort\b"#,
        #"\baf\s+act\b"#,
        #"\baf\s+run\b"#,
        #"\brun\.done\b"#,
        #"\bL[0-3]\b"#,
        #"codeden"#,
        #"no_git_sha"#,
        #"SOUL\s+SHA-256"#,
        #"scope\.grade"#
    ]

    private let forbiddenExternalBrands: [String] = [
        "orca",
        "rakazo",
        "hermes",
        "openclaw",
        "nanoclaw",
        "goose",
        "paseo"
    ]

    private func assertNoForbiddenCopy(_ texts: [String], context: String, file: StaticString = #filePath, line: UInt = #line) {
        for text in texts {
            for pattern in forbiddenInternalJargonPatterns {
                XCTAssertNil(
                    text.range(of: pattern, options: [.regularExpression, .caseInsensitive]),
                    "Forbidden internal jargon (\(pattern)) leaked in \(context): \(text)",
                    file: file,
                    line: line
                )
            }
            for brand in forbiddenExternalBrands {
                XCTAssertNil(
                    text.range(of: "\\b\(brand)\\b", options: [.regularExpression, .caseInsensitive]),
                    "Forbidden external brand (\(brand)) leaked in \(context): \(text)",
                    file: file,
                    line: line
                )
            }
        }
    }

    func testPrimaryLabelInventoryHasZeroForbiddenInternalJargonOrExternalBrands() {
        let inventory = UserFacingCopy.primaryLabelInventory
        XCTAssertFalse(inventory.isEmpty)
        assertNoForbiddenCopy(inventory, context: "UserFacingCopy.primaryLabelInventory")
        for text in inventory {
            XCTAssertFalse(text.contains("확신"), "Forbidden overconfidence word leaked: \(text)")
            XCTAssertFalse(text.contains("정답"), "Forbidden overconfidence word leaked: \(text)")
        }
        XCTAssertEqual(UserFacingCopy.botRoleLabelKo("codebase-gardener"), "코드 정원사")
        XCTAssertEqual(UserFacingCopy.botRoleLabelKo("codebase_gardener"), "코드 정원사")
    }

    @MainActor
    func testAppTabAndRouterFollowAdr0005FourNounMentalModel() {
        XCTAssertEqual(AppTab.allCases, [.home, .confirmations, .projects, .bots])
        XCTAssertEqual(AppTab.allCases.map(\.title), ["대화", "확인", "프로젝트", "봇"])

        let router = AppRouter()
        XCTAssertEqual(router.selectedTab, .home)

        router.push(.settings)
        XCTAssertEqual(router.homePath, [.settings])

        router.selectedTab = .confirmations
        router.push(.approval(approvalId: "apr_1"))
        XCTAssertEqual(router.confirmationsPath, [.approval(approvalId: "apr_1")])

        router.selectedTab = .projects
        router.push(.runEvidence(cardId: "run:1"))
        router.push(.projectSession(projectId: "p", sessionId: "sess-1", projectName: "agentflow-desk", initialTitle: "하잉"))
        XCTAssertEqual(
            router.projectsPath,
            [
                .runEvidence(cardId: "run:1"),
                .projectSession(projectId: "p", sessionId: "sess-1", projectName: "agentflow-desk", initialTitle: "하잉")
            ]
        )

        router.selectedTab = .bots
        router.push(.botThread(botId: "b1", botName: "코딩봇", runId: nil))
        XCTAssertEqual(router.botsPath, [.botThread(botId: "b1", botName: "코딩봇", runId: nil)])
    }

    func testApprovalModeAndDeliverableAndEvidenceMappingsMatchAdr0005() {
        XCTAssertEqual(ApprovalMode(autonomyLevel: 0).labelKo, "매번 확인")
        XCTAssertEqual(ApprovalMode(autonomyLevel: 1).labelKo, "위험할 때만 확인")
        XCTAssertEqual(ApprovalMode(autonomyLevel: 2).labelKo, "바로 실행")
        XCTAssertEqual(ApprovalMode(autonomyLevel: 3).labelKo, "바로 실행")

        let reportDeliverable = DeliverableReceipt(
            id: "del-report",
            runId: "run-1",
            type: "research_report",
            artifactSha256: "aaaa",
            sealedSha256: "bbbb",
            gitSha: nil,
            unverifiedChecks: ["deliverable:del-report: no_git_sha"]
        )
        XCTAssertEqual(reportDeliverable.primaryActionLabelKo, "보고서 열기")

        let unverifiedPatch = DeliverableReceipt(
            id: "del-patch-pending",
            runId: "run-2",
            type: "pr_patch",
            artifactSha256: "cccc",
            sealedSha256: "dddd",
            gitSha: nil,
            unverifiedChecks: ["deliverable:del-patch-pending: no_git_sha"]
        )
        XCTAssertEqual(unverifiedPatch.primaryActionLabelKo, "변경 검증 대기")

        let verifiedPatch = DeliverableReceipt(
            id: "del-patch-done",
            runId: "run-3",
            type: "pr_patch",
            artifactSha256: "eeee",
            sealedSha256: "ffff",
            gitSha: "abc123def456"
        )
        XCTAssertEqual(verifiedPatch.primaryActionLabelKo, "완료·검증됨")

        let verifiedEvidence = RunEvidence(
            runId: "run-3",
            projectId: "p1",
            title: "Patch",
            cardState: .readyToMerge,
            diffFiles: [],
            visualItems: [],
            pullRequest: nil,
            actions: []
        )
        let pendingEvidence = RunEvidence(
            runId: "run-4",
            projectId: "p1",
            title: "Draft",
            cardState: .working,
            diffFiles: [],
            visualItems: [],
            pullRequest: nil,
            actions: []
        )
        XCTAssertEqual(verifiedEvidence.verificationStatusLabelKo, "완료·검증됨")
        XCTAssertEqual(pendingEvidence.verificationStatusLabelKo, "변경 검증 대기")
    }

    @MainActor
    func testApprovalPrimaryFactsExcludeRawIdentifiersWhileDiagnosticsPreserveReceipts() {
        let now = Date(timeIntervalSince1970: 1_764_115_200)
        let summary = ApprovalSummary(
            tool: "af_delegate",
            target: "agentflow-desk",
            amount: nil,
            actionClass: .afDelegate,
            sha256: "0123456789abcdef0123456789abcdef",
            epoch: 4,
            botName: "코딩봇",
            createdAt: now
        )
        let approval = ApprovalRequest(
            id: "apr_42",
            botId: "bot_coding",
            botName: "코딩봇",
            runId: "run_99",
            actionId: "act_1",
            actionClass: .afDelegate,
            title: "작업 맡기기",
            authorityTool: "af_delegate",
            authorityTarget: "agentflow-desk",
            payloadSha256: "0123456789abcdef0123456789abcdef",
            botExplanation: "저장소 변경을 진행합니다.",
            reversible: false,
            tainted: false,
            policyEpoch: 4,
            createdAt: now,
            expiresAt: now.addingTimeInterval(300),
            summary: summary
        )

        let primaryFacts = ApprovalDetailView.verifiedFacts(approval)
        let primaryStrings = primaryFacts.flatMap { [$0.label, $0.value] }
        assertNoForbiddenCopy(primaryStrings, context: "ApprovalDetailView.verifiedFacts")
        XCTAssertTrue(primaryFacts.contains { $0.label == "행동" && $0.value == "작업 맡기기" })
        XCTAssertTrue(primaryFacts.contains { $0.label == "대상" && $0.value == "agentflow-desk" })
        XCTAssertTrue(primaryFacts.contains { $0.label == "영향" && $0.value == "되돌릴 수 없음" })
        XCTAssertFalse(primaryFacts.contains { $0.label == "tool" || $0.label == "epoch" })

        let diagnostics = ApprovalDetailView.diagnosticFacts(approval)
        XCTAssertTrue(diagnostics.contains { $0.label == "도구" && $0.value.contains("af_delegate") })
        XCTAssertTrue(diagnostics.contains { $0.label == "정책 세대" && $0.value.contains("4") })
        XCTAssertTrue(diagnostics.contains { $0.label == "요청 ID" && $0.value == "apr_42" })
    }

    func testMobileCapabilityRefusalMappingTranslatesDesktopOwnerRequired() {
        let translated = UserFacingCopy.refusalMessageKo(
            code: "desktop_owner_required",
            fallback: "desktop_owner_required"
        )
        XCTAssertEqual(translated, "이 요청은 데스크톱에서 직접 확인해야 합니다.")
        assertNoForbiddenCopy([translated], context: "desktop_owner_required refusal")

        let card = BoardCard(
            id: "run:1",
            title: "PR 검토",
            cardState: .readyToMerge,
            waitingKind: .human,
            kindTag: "pr_review",
            origin: .afRun(project: "p1", run: "run_1"),
            characterSeed: "run_1"
        )
        XCTAssertEqual(card.primaryCategoryLabelKo, "코딩 작업")
        XCTAssertEqual(card.localizedKindLabelKo, "PR 검토")
        XCTAssertEqual(card.projectId, "p1")
        assertNoForbiddenCopy(
            [card.primaryCategoryLabelKo, card.localizedKindLabelKo ?? ""],
            context: "BoardCard primary labels"
        )
    }

    func testVisualSystemPurpleAccentPrimaryCtaAndAmberReservedForNeedsYou() {
        for palette in [AgentFlowPalette.dark, AgentFlowPalette.light] {
            XCTAssertNotEqual(palette.action, palette.actionInk)
            XCTAssertNotEqual(palette.action, palette.needs)
            XCTAssertNotEqual(palette.action, palette.ember)
            XCTAssertNotEqual(palette.accentTint, palette.accentTintInk)
        }
    }

    func testDecisionCardPresentationHasZeroForbiddenInternalJargonOrExternalBrands() {
        let card = RoomOwnerCard(
            cardId: "c-hygiene", kind: .actionProposal,
            options: [RoomOwnerCardOption(optionId: "a", actionKind: .startCodingNewBranch, label: "A", claims: DecisionOptionClaims(
                impact: [DecisionEvidenceClaim(text: "영향", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.swift", line: 1)])]
            ))],
            evidenceJson: "{}",
            decisionEvidence: DecisionCardEvidence(
                recommendation: DecisionRecommendation(optionId: "a", reason: "근거 기준", evidence: [DecisionEvidenceItem(kind: "file_line", path: "src/a.swift", line: 1)]),
                unverified: [DecisionUnverifiedItem(text: "미확인", optionId: "a", field: "impact", origin: "host", code: "invalid_evidence")],
                unverifiedOverflow: 1,
                triangulation: DecisionCardTriangulation(mode: .auto, independence: .sameProvider, outcome: .split)
            ),
            evidenceState: .present
        )
        let texts = DecisionCardPresentation(roomCard: card).allVisibleTexts
        XCTAssertFalse(texts.isEmpty)
        assertNoForbiddenCopy(texts, context: "DecisionCardPresentation.allVisibleTexts")
    }
}
