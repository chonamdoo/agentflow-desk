import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowFeatures

final class HomeShellUiTests: XCTestCase {
    func testHomeGreetingCoversAllHoursInKorean() throws {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = try XCTUnwrap(TimeZone(secondsFromGMT: 0))

        func date(hour: Int) throws -> Date {
            try XCTUnwrap(
                calendar.date(from: DateComponents(year: 2026, month: 11, day: 29, hour: hour, minute: 15))
            )
        }

        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 0), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 4), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 5), calendar: calendar), "좋은 아침이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 11), calendar: calendar), "좋은 아침이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 12), calendar: calendar), "좋은 오후예요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 17), calendar: calendar), "좋은 오후예요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 18), calendar: calendar), "즐거운 저녁이에요")
        XCTAssertEqual(HomeGreeting.greeting(for: try date(hour: 23), calendar: calendar), "즐거운 저녁이에요")
    }

    func testConnectionPillStatesAndIdleBannerVisibility() {
        let unpairedTop = HomeConnectionPillState.resolve(isConnected: false, pendingConfirmations: 4)
        XCTAssertEqual(unpairedTop.title, "기기 연결")
        XCTAssertEqual(unpairedTop.action, .pair)
        XCTAssertEqual(unpairedTop.tone, .idle)

        let connectedCalmTop = HomeConnectionPillState.resolve(isConnected: true, pendingConfirmations: 0)
        XCTAssertEqual(connectedCalmTop.title, "Desk 연결됨")
        XCTAssertEqual(connectedCalmTop.action, .openSettings)
        XCTAssertEqual(connectedCalmTop.tone, .done)

        let connectedNeedsTop = HomeConnectionPillState.resolve(isConnected: true, pendingConfirmations: 3)
        XCTAssertEqual(connectedNeedsTop.title, "확인 3")
        XCTAssertEqual(connectedNeedsTop.action, .openConfirmations)
        XCTAssertEqual(connectedNeedsTop.tone, .needs)

        XCTAssertNil(HomeConnectionPillState.resolveIdleBanner(isConnected: true, pendingConfirmations: 0))
        XCTAssertEqual(
            HomeConnectionPillState.resolveIdleBanner(isConnected: true, pendingConfirmations: 2)?.title,
            "확인 필요 2건"
        )
        XCTAssertEqual(
            HomeConnectionPillState.resolveIdleBanner(isConnected: false, pendingConfirmations: 0)?.action,
            .pair
        )
    }

    func testComposerStateHelperAndQuickActions() {
        XCTAssertEqual(HomeComposerStateHelper.placeholder, "메시지나 작업을 입력하세요")
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "", isConnected: true, isSending: false))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "   \n\t ", isConnected: true, isSending: false))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "작업 상태 확인", isConnected: true, isSending: true))
        XCTAssertFalse(HomeComposerStateHelper.canSend(text: "작업 상태 확인", isConnected: false, isSending: false))
        XCTAssertTrue(HomeComposerStateHelper.canSend(text: "  작업 상태 확인  ", isConnected: true, isSending: false))
        XCTAssertEqual(HomeComposerStateHelper.trimmedPrompt("  안녕  \n"), "안녕")

        let connectedActions = HomeComposerStateHelper.quickActions(isConnected: true)
        XCTAssertEqual(connectedActions.count, 4)
        XCTAssertTrue(connectedActions.contains { $0.destination == .openConfirmations })
        XCTAssertTrue(connectedActions.contains { $0.destination == .openProjects })

        let disconnectedActions = HomeComposerStateHelper.quickActions(isConnected: false)
        XCTAssertEqual(disconnectedActions.map(\.destination), [.openPair, .openProjects])
    }

    func testQuickAccessItemsCoverAllSixDestinationsAndBadges() {
        let items = HomeQuickAccessItem.items(
            unreadCount: 5,
            qaPendingCount: 2,
            estopActive: true,
            activeHostLabel: "Mac Studio"
        )
        XCTAssertEqual(items.map(\.id), [.projects, .qa, .notifications, .halt, .settings, .pair])

        let qa = items.first { $0.id == .qa }
        XCTAssertEqual(qa?.title, "모바일 QA")
        XCTAssertEqual(qa?.badgeText, "2")
        XCTAssertEqual(qa?.badgeTone, .needs)

        let notifications = items.first { $0.id == .notifications }
        XCTAssertEqual(notifications?.badgeText, "5")
        XCTAssertEqual(notifications?.badgeTone, .running)

        let halt = items.first { $0.id == .halt }
        XCTAssertEqual(halt?.title, UserFacingCopy.globalHaltLabel)
        XCTAssertEqual(halt?.badgeText, "멈춤 중")
        XCTAssertEqual(halt?.badgeTone, .failed)

        let pair = items.first { $0.id == .pair }
        XCTAssertTrue(pair?.subtitle.contains("Mac Studio") == true)

        let calmItems = HomeQuickAccessItem.items(
            unreadCount: 0,
            qaPendingCount: 0,
            estopActive: false,
            activeHostLabel: nil
        )
        XCTAssertNil(calmItems.first { $0.id == .qa }?.badgeText)
        XCTAssertNil(calmItems.first { $0.id == .notifications }?.badgeText)
        XCTAssertNil(calmItems.first { $0.id == .halt }?.badgeText)
    }

    func testRootShellTabBarAutoHidesOnKeyboardAndBotThread() {
        XCTAssertTrue(
            RootShellVisibility.shouldShowTabBar(keyboardVisible: false, selectedTab: .home, botsPath: [])
        )
        XCTAssertFalse(
            RootShellVisibility.shouldShowTabBar(keyboardVisible: true, selectedTab: .home, botsPath: [])
        )
        XCTAssertTrue(
            RootShellVisibility.shouldShowTabBar(keyboardVisible: false, selectedTab: .bots, botsPath: [.botCatalog])
        )
        XCTAssertFalse(
            RootShellVisibility.shouldShowTabBar(
                keyboardVisible: false,
                selectedTab: .bots,
                botsPath: [.botThread(botId: "b1", botName: "코딩봇", runId: nil)]
            )
        )
        XCTAssertTrue(
            RootShellVisibility.shouldShowTabBar(
                keyboardVisible: false,
                selectedTab: .home,
                botsPath: [.botThread(botId: "b1", botName: "코딩봇", runId: nil)]
            )
        )
    }

    @MainActor
    func testHomeShellViewsConstructCleanly() {
        let boardStore = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let orchestratorStore = OrchestratorStore(
            initialState: OrchestratorState(
                messages: [
                    OrchestratorMessage(id: "u1", role: .user, text: "오늘 작업 요약해 줘", timestamp: Date()),
                    OrchestratorMessage(id: "a1", role: .orchestrator, text: "진행 중인 작업은 1건입니다.", timestamp: Date())
                ]
            ),
            reducer: OrchestratorReducer()
        ) { _, _ in }
        let connectionStore = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }

        let briefingView = BriefingView(
            board: boardStore,
            orchestrator: orchestratorStore,
            connection: connectionStore,
            unreadCount: 2,
            qaPendingCount: 1,
            estopActive: false
        )
        let tabBar = AgentFlowTabBar(selection: .home, confirmationsBadgeCount: 12) { _ in }
        let tabReference = TabNavigationReferenceView()
        let quickAccess = HomeQuickAccessSheet(
            items: HomeQuickAccessItem.items(
                unreadCount: 1,
                qaPendingCount: 2,
                estopActive: false,
                activeHostLabel: "Desk"
            ),
            activeHostLabel: "Desk",
            onSelect: { _ in },
            onClose: {}
        )
        let topChrome = HomeTopChrome(
            pillState: .resolve(isConnected: true, pendingConfirmations: 2),
            hasAttentionDot: true,
            estopActive: false,
            onOpenDrawer: {},
            onTapPill: {}
        )
        let idleHero = HomeIdleHero(
            greeting: "좋은 아침이에요",
            idlePill: .resolveIdleBanner(isConnected: false, pendingConfirmations: 0),
            onTapPill: { _ in }
        )
        let userBubble = HomeUserBubble(text: "안녕")
        let assistantProse = HomeAssistantProse(text: "안녕하세요")

        XCTAssertNotNil(briefingView.body)
        XCTAssertNotNil(tabBar.body)
        XCTAssertNotNil(tabReference.body)
        XCTAssertNotNil(quickAccess.body)
        XCTAssertNotNil(topChrome.body)
        XCTAssertNotNil(idleHero.body)
        XCTAssertNotNil(userBubble.body)
        XCTAssertNotNil(assistantProse.body)
    }
}
