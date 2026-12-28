@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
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
        for tab in AgentFlowTabLayout.phone.destinations {
            XCTAssertNotNil(screen.element("main-tab-\(tab.rawValue)"))
        }
        let confirmations = try XCTUnwrap(screen.element("main-tab-\(AppTab.confirmations.rawValue)") as AnyObject?)
        XCTAssertEqual(confirmations.accessibilityLabel?(), "확인, 3건")
        let tabFrame = try XCTUnwrap(screen.frame("main-tab-\(AppTab.confirmations.rawValue)"))
        XCTAssertGreaterThanOrEqual(tabFrame.height, AgentFlowTabBar.activePillHeight)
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

    func testBoardCategoryFilterMatchesRealDtoProducedCardKinds() throws {
        let state = try JSONDecoder().decode(
            AfStateDTO.self,
            from: Data("""
            {
              "projects": [
                {
                  "id": "p1",
                  "path": "/Users/me/desk",
                  "cards": [
                    {"key": "k-q", "title": "실행 방향 확인", "run": "r-q", "card_state": "NEEDS_YOU"},
                    {"key": "k-b", "title": "빌드 실패", "run": "r-b", "card_state": "BLOCKED"},
                    {"key": "k-m", "title": "PR #12", "run": "r-m", "card_state": "READY_TO_MERGE"},
                    {"key": "k-w", "title": "백오프 대기", "run": "r-w", "card_state": "WORKING"}
                  ],
                  "runs": [
                    {"run": "r-q", "project": "p1", "card_state": "NEEDS_YOU", "waiting": {"kind": "human"}},
                    {"run": "r-b", "project": "p1", "card_state": "BLOCKED", "waiting": {"kind": "controller"}},
                    {"run": "r-m", "project": "p1", "card_state": "READY_TO_MERGE", "waiting": {"kind": "ci"}},
                    {"run": "r-w", "project": "p1", "card_state": "WORKING", "waiting": {"kind": "provider_backoff"}}
                  ],
                  "prs": [
                    {"run": "r-m", "sha": "abc123", "url": "https://example.invalid/pr/12", "merged": false}
                  ]
                }
              ]
            }
            """.utf8)
        )
        let approvalsList = try JSONDecoder().decode(
            ApprovalsListResponseDTO.self,
            from: Data("""
            {
              "approvals": [
                {"approvalId": "ap-1", "botId": "b1", "runId": "r1", "actionClass": "write_external", "title": "배포 승인"}
              ],
              "cards": [
                {
                  "approvalId": "needs_you:r-stop",
                  "cardId": "card-stop",
                  "source": "needs_you_run",
                  "botId": "b1",
                  "botName": "중단된 작업 확인",
                  "runId": "r-stop",
                  "descriptor": {"actionClass": "resume_run", "tool": "run.resume"}
                }
              ]
            }
            """.utf8)
        )
        let approvals = approvalsList.approvals.map { DtoMapper.mapApproval($0) }
            + DtoMapper.mapStoppedRuns(approvalsList.cards)
        let snapshot = SurfaceMapper.board(state: state, approvals: approvals)

        let approvalCard = try XCTUnwrap(snapshot.cards.first { $0.id == "approval:ap-1" })
        let stoppedRunCard = try XCTUnwrap(snapshot.cards.first { $0.id == "approval:needs_you:r-stop" })
        let questionCard = try XCTUnwrap(snapshot.cards.first { $0.id == "run:r-q" })
        let batchCard = try XCTUnwrap(snapshot.cards.first { $0.id == "run:r-b" })
        let mergeCard = try XCTUnwrap(snapshot.cards.first { $0.id == "run:r-m" })
        let workingCard = try XCTUnwrap(snapshot.cards.first { $0.id == "run:r-w" })
        let prs = snapshot.pullRequests

        for card in [approvalCard, stoppedRunCard, questionCard, batchCard, mergeCard, workingCard] {
            XCTAssertTrue(BoardCategoryFilter.all.matches(card, pullRequests: prs))
        }

        XCTAssertTrue(BoardCategoryFilter.approval.matches(approvalCard, pullRequests: prs))
        XCTAssertTrue(BoardCategoryFilter.approval.matches(stoppedRunCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.approval.matches(questionCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.approval.matches(batchCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.approval.matches(mergeCard, pullRequests: prs))

        XCTAssertTrue(BoardCategoryFilter.question.matches(questionCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.question.matches(approvalCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.question.matches(batchCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.question.matches(mergeCard, pullRequests: prs))

        XCTAssertTrue(BoardCategoryFilter.batch.matches(batchCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.batch.matches(approvalCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.batch.matches(questionCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.batch.matches(mergeCard, pullRequests: prs))

        XCTAssertTrue(BoardCategoryFilter.merge.matches(mergeCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.merge.matches(approvalCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.merge.matches(questionCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.merge.matches(batchCard, pullRequests: prs))
        XCTAssertFalse(BoardCategoryFilter.merge.matches(workingCard, pullRequests: prs))
    }

    func testOpenInboxApprovalAndPrReviewBothReachBoardAndMergeFilter() throws {
        let inbox = try JSONDecoder().decode(
            [InboxItemDTO].self,
            from: Data("""
            [
              {
                "id": "qa-inbox-approval-1",
                "kind": "approval",
                "status": "open",
                "title": "5%에게 먼저 배포할까요?",
                "projectId": "p1",
                "createdAt": 1764000000000
              },
              {
                "id": "qa-inbox-pr-1",
                "kind": "pr_review",
                "status": "open",
                "title": "PR #482를 머지할까요?",
                "projectId": "p1",
                "createdAt": 1764000001000
              }
            ]
            """.utf8)
        )
        let state = try JSONDecoder().decode(AfStateDTO.self, from: Data(#"{"projects":[]}"#.utf8))
        let approvals = inbox.map(DtoMapper.mapInboxApproval)
        let snapshot = SurfaceMapper.board(state: state, approvals: approvals)
        let board = BoardState(cards: BoardState.ordered(snapshot.cards), pullRequests: snapshot.pullRequests, hasLoaded: true)

        XCTAssertEqual(board.titleCount, 2)
        XCTAssertEqual(board.visibleAttention.count, 2)
        XCTAssertEqual(
            board.visibleAttention.filter { BoardCategoryFilter.approval.matches($0, pullRequests: board.pullRequests) }.map(\.title),
            ["5%에게 먼저 배포할까요?"]
        )
        XCTAssertEqual(
            board.visibleAttention.filter { BoardCategoryFilter.merge.matches($0, pullRequests: board.pullRequests) }.map(\.title),
            ["PR #482를 머지할까요?"]
        )
        XCTAssertEqual(
            board.visibleAttention.first { $0.id == "approval:qa-inbox-pr-1" }?.kindTag,
            "pr_review"
        )
        XCTAssertEqual(
            board.visibleAttention.first { $0.id == "approval:qa-inbox-pr-1" }?.cardState,
            .readyToMerge
        )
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

        let project = ProjectSummary(
            id: "p1",
            name: "desk",
            path: "/Users/me/desk",
            activeSessions: 0,
            needsYouCount: 0,
            cardState: .idle,
            sessions: [
                ProjectSessionSummary(
                    id: "s3",
                    projectId: "p1",
                    title: "orchestrator session",
                    status: "idle",
                    role: "orchestrator"
                ),
                custom
            ]
        )
        let koProjection = ProjectSessionProjection.build(projects: [project], query: "총괄 대화")
        XCTAssertEqual(koProjection.items.map(\.session.id), ["s3"])
        let rawProjection = ProjectSessionProjection.build(projects: [project], query: "orchestrator")
        XCTAssertTrue(rawProjection.items.isEmpty)

        let koMatches = WorkspaceMatches([project], query: "총괄 대화")
        XCTAssertEqual(koMatches.conversations.map(\.session.id), ["s3"])
        let rawMatches = WorkspaceMatches([project], query: "orchestrator")
        XCTAssertTrue(rawMatches.conversations.isEmpty)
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
    func testHomeUserBubbleRendersTextAndOptionalCancelledRestoreAction() {
        #if os(macOS)
        var restored: String?
        let screen = HostedScreen(
            HomeUserBubble(
                text: "안녕",
                turnState: .cancelled,
                caption: "취소됨",
                restorableUnsentText: "안녕",
                onRestoreUnsent: { restored = $0 }
            )
            .frame(width: 320)
        )
        defer { screen.close() }
        XCTAssertTrue(screen.shows("안녕"))
        XCTAssertTrue(screen.shows("취소됨"))
        XCTAssertTrue(screen.press("home-msg-restore-button"))
        XCTAssertEqual(restored, "안녕")
        #endif
    }

    func testRadioSelectedUsesDistinctStoredColorsPerColorScheme() {
        XCTAssertNotEqual(AgentFlowPalette.light.radioSelected, AgentFlowPalette.dark.radioSelected)
    }
}
