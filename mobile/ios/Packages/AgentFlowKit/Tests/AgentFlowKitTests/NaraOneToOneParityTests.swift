import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import XCTest

final class NaraOneToOneParityTests: XCTestCase {
    @MainActor
    func testFloatingTabBarGeometryMatchesPrototypeMetrics() {
        XCTAssertEqual(AgentFlowTabBar.trackInset, 6)
        XCTAssertEqual(AgentFlowTabBar.activePillHeight, 54)
        XCTAssertEqual(AgentFlowTabBar.outerHorizontalMargin, 16)
        XCTAssertEqual(AgentFlowTabBar.trackHeight, 66)
    }

    @MainActor
    func testOneDepthTabsShowFloatingBarAndTwoDepthRoutesHideIt() {
        let router = AppRouter()
        router.selectedTab = .home
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: true), .hidden)

        router.selectedTab = .confirmations
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)

        router.selectedTab = .projects
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)

        router.projectDetailId = "proj-1"
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.projectDetailId = nil

        router.push(.settings)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.closeSettings()

        router.push(.notifications)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
    }

    func testModelPickerStripsLeadingDotsAndDeduplicatesDefaultRows() {
        XCTAssertEqual(ComposerModelFormatters.shortChipTitle("Alpha · Fable 5.2", provider: "Alpha"), "Fable 5.2")
        XCTAssertEqual(ComposerModelFormatters.shortChipTitle("alpha · Sonnet 5.6", provider: "alpha"), "Sonnet 5.6")
        XCTAssertEqual(ComposerModelFormatters.shortChipTitle(" · Haiku 5.5", provider: nil), "Haiku 5.5")
        XCTAssertEqual(
            ComposerModelFormatters.shortChipTitle("Beta · Default (recommended)", provider: "Beta"),
            "기본 (권장)"
        )

        let defaultCatalog = ComposerModel(
            accountId: "a1",
            provider: "alpha",
            model: "default",
            label: "Alpha · Default (recommended)",
            providerLabel: "Alpha",
            efforts: []
        )
        let namedCatalog = ComposerModel(
            accountId: "a1",
            provider: "alpha",
            model: "alpha-pro",
            label: "Alpha · Pro 1.0",
            providerLabel: "Alpha",
            efforts: ["low", "high"]
        )
        XCTAssertTrue(
            ComposerModelFormatters.isCatalogDefaultDuplicate(
                defaultCatalog,
                provider: "alpha",
                providerName: "Alpha"
            )
        )
        XCTAssertFalse(
            ComposerModelFormatters.isCatalogDefaultDuplicate(
                namedCatalog,
                provider: "alpha",
                providerName: "Alpha"
            )
        )
        XCTAssertEqual(
            ComposerModelFormatters.displayModelTitle(namedCatalog, provider: "alpha", providerName: "Alpha"),
            "Pro 1.0"
        )
    }

    func testBoardCategoryFilterMatchesApprovalsQuestionsBatchesAndMerges() {
        let approvalCard = BoardCard(
            id: "c1",
            title: "배포 승인",
            cardState: .needsYou,
            waitingKind: .human,
            origin: .approval(approvalId: "ap-1"),
            characterSeed: "s1"
        )
        let questionCard = BoardCard(
            id: "c2",
            title: "설계 질문",
            cardState: .needsYou,
            waitingKind: .human,
            kindTag: "question",
            origin: .afRun(project: "p1", run: "r2"),
            characterSeed: "s2"
        )
        let batchCard = BoardCard(
            id: "c3",
            title: "테스트 모음",
            cardState: .needsYou,
            waitingKind: .human,
            kindTag: "batch",
            origin: .afRun(project: "p1", run: "r3"),
            characterSeed: "s3"
        )
        let mergeCard = BoardCard(
            id: "c4",
            title: "PR #12",
            cardState: .needsYou,
            waitingKind: .ci,
            origin: .afRun(project: "p1", run: "r4"),
            characterSeed: "s4"
        )
        let prs = [RunPullRequest(run: "r4", sha: "abc123", url: "https://example.invalid/pr/12", merged: false)]

        XCTAssertTrue(BoardCategoryFilter.approval.matches(approvalCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.approval.matches(mergeCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.question.matches(questionCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.batch.matches(batchCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.merge.matches(mergeCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.all.matches(approvalCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.all.matches(mergeCard, pullRequests: prs))
    }

    func testDisplayTitleHidesRawOrchestratorSessionAndPreservesCustomTitles() {
        let orchestrator = ProjectSessionSummary(
            id: "s1",
            projectId: "",
            title: "orchestrator session",
            status: "idle",
            role: "orchestrator"
        )
        let custom = ProjectSessionSummary(
            id: "s2",
            projectId: "p1",
            title: "결제 오류 원인 정리",
            status: "idle"
        )
        XCTAssertEqual(ProjectSessionProjection.displayTitle(for: orchestrator), "총괄 대화")
        XCTAssertEqual(ProjectSessionProjection.displayTitle(for: custom), "결제 오류 원인 정리")
        XCTAssertEqual(ProjectSessionProjection.projectlessBadge(for: custom), "일반 대화")
    }

    @MainActor
    func testComposerMetricsMatchPrototypeSpec() {
        XCTAssertEqual(ComposerLayoutMetrics.minHeight, 96)
        XCTAssertEqual(ComposerLayoutMetrics.radius, AgentFlowRadius.xl)
        XCTAssertEqual(ComposerLayoutMetrics.cardInset + ComposerLayoutMetrics.textInset, 16)
    }
}
