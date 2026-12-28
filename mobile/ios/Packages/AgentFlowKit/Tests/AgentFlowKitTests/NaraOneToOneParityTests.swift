import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

final class NaraOneToOneParityTests: XCTestCase {
    @MainActor
    func testFloatingTabBarRendersAccessibleTargetsAndSelectsTab() throws {
        #if os(macOS)
        var selected: AppTab?
        let screen = HostedScreen(
            AgentFlowTabBar(selection: .home, confirmationsBadgeCount: 3) { tab in
                selected = tab
            }
            .frame(width: 358)
        )
        defer { screen.close() }
        XCTAssertGreaterThanOrEqual(screen.contentFrame.height, AgentFlowTabBar.activePillHeight)
        XCTAssertTrue(screen.press("main-tab-\(AppTab.confirmations.rawValue)"))
        XCTAssertEqual(selected, .confirmations)
        #endif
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

    func testBoardCategoryFilterMatchesRealDtoProducedCardKinds() {
        let approvalCard = BoardCard(
            id: "approval:ap-1",
            title: "배포 승인",
            cardState: .needsYou,
            waitingKind: .human,
            kindTag: "approval",
            origin: .approval(approvalId: "ap-1"),
            characterSeed: "s1"
        )
        let stoppedRunApproval = BoardCard(
            id: "approval:ap-2",
            title: "중단된 작업 확인",
            cardState: .needsYou,
            waitingKind: .human,
            kindTag: nil,
            origin: .approval(approvalId: "ap-2"),
            characterSeed: "s2"
        )
        let prReviewCard = BoardCard(
            id: "run:r3",
            title: "PR #12",
            cardState: .readyToMerge,
            waitingKind: .ci,
            kindTag: "pr_review",
            origin: .afRun(project: "p1", run: "r3"),
            characterSeed: "s3"
        )
        let blockedRunCard = BoardCard(
            id: "run:r4",
            title: "빌드 실패",
            cardState: .blocked,
            waitingKind: .providerBackoff,
            kindTag: "run_failed",
            origin: .afRun(project: "p1", run: "r4"),
            characterSeed: "s4"
        )
        let prs = [RunPullRequest(run: "r3", sha: "abc123", url: "https://example.invalid/pr/12", merged: false)]

        XCTAssertTrue(BoardCategoryFilter.approval.matches(approvalCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.approval.matches(stoppedRunApproval, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.approval.matches(prReviewCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.merge.matches(prReviewCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.merge.matches(blockedRunCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.all.matches(blockedRunCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.all.matches(prReviewCard, pullRequests: prs))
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

    func testSettingsSearchFindsRenamedKoreanMenusAndExposesAllPreferences() {
        let defaultMatches = DeskPreference.matches("", parallelReviewAvailable: false)
        XCTAssertEqual(Set(defaultMatches), Set(DeskPreference.allCases.filter { $0 != .codeReview }))
        XCTAssertEqual(Set(DeskPreference.matches("", parallelReviewAvailable: true)), Set(DeskPreference.allCases))
        XCTAssertTrue(DeskPreference.matches("말하기").contains(.notifications))
        XCTAssertTrue(DeskPreference.matches("권한과 안전").contains(.permissions))
        XCTAssertTrue(DeskPreference.matches("이 서버").contains(.diagnostics))
        XCTAssertTrue(DeskPreference.matches("화면과 언어").contains(.general))
        XCTAssertTrue(DeskPreference.matches("서비스 연결").contains(.connectors))
    }

    @MainActor
    func testSessionHeaderTitleRendersSingleLineTitleOnly() throws {
        #if os(macOS)
        let screen = HostedScreen(
            SessionHeaderTitle(
                title: "결제 오류 점검",
                subtitle: "agentflow · 진행 중",
                onOpenHost: {}
            )
            .frame(width: 240, height: 60)
        )
        defer { screen.close() }
        let header = try XCTUnwrap(screen.element("session-header-host") as AnyObject?)
        XCTAssertEqual(header.accessibilityLabel?(), "결제 오류 점검")
        #endif
    }

    @MainActor
    func testHomeUserBubbleFitsInsideNarrowViewport() {
        #if os(macOS)
        let screen = HostedScreen(
            HomeUserBubble(text: "안녕")
                .frame(width: 320)
        )
        defer { screen.close() }
        XCTAssertLessThanOrEqual(screen.contentFrame.width, 320)
        XCTAssertGreaterThan(screen.contentFrame.height, 0)
        #endif
    }

    func testRadioSelectedUsesDistinctStoredColorsPerColorScheme() {
        XCTAssertNotEqual(AgentFlowPalette.light.radioSelected, AgentFlowPalette.dark.radioSelected)
    }
}
