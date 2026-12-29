@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

final class NaraIosShellAndDrawerTests: XCTestCase {
    @MainActor
    func testIconOnlyTabBarHidesVisibleLabelsKeepsAccessibilityAndTouchTargets() throws {
        let dark = AgentFlowPalette.resolved(for: .dark)
        XCTAssertEqual(dark.tabBarTrack, dark.s1)
        XCTAssertEqual(dark.tabBarActivePill, dark.s3)
        let light = AgentFlowPalette.resolved(for: .light)
        XCTAssertEqual(light.tabBarTrack, light.lift)
        XCTAssertEqual(light.tabBarActivePill, light.bg)

        #if os(macOS)
        for width in [CGFloat(320), CGFloat(390), CGFloat(568)] {
            var selected: AppTab?
            let screen = HostedScreen(
                AgentFlowTabBar(selection: .home, confirmationsBadgeCount: 3) { tab in
                    selected = tab
                }
                .frame(width: width)
            )
            defer { screen.close() }

            let staticTexts = Self.staticTextValues(in: screen)
            XCTAssertFalse(staticTexts.contains("대화"))
            XCTAssertFalse(staticTexts.contains("확인"))
            XCTAssertFalse(staticTexts.contains("프로젝트"))

            for tab in AgentFlowTabLayout.phone.destinations {
                let id = "main-tab-\(tab.rawValue)"
                let frame = try XCTUnwrap(screen.frame(id), "missing \(id) at width \(width)")
                XCTAssertGreaterThanOrEqual(frame.height, AgentFlowTabBar.activePillHeight)
                XCTAssertGreaterThanOrEqual(frame.width, AgentFlowComponentSize.controlMd)
            }
            let home = try XCTUnwrap(screen.element("main-tab-home") as AnyObject?)
            XCTAssertEqual(home.accessibilityLabel?(), "대화")
            let confirmations = try XCTUnwrap(screen.element("main-tab-confirmations") as AnyObject?)
            XCTAssertEqual(confirmations.accessibilityLabel?(), "확인, 3건")
            let projects = try XCTUnwrap(screen.element("main-tab-projects") as AnyObject?)
            XCTAssertEqual(projects.accessibilityLabel?(), "프로젝트")
            XCTAssertTrue(screen.press("main-tab-confirmations"))
            XCTAssertEqual(selected, .confirmations)
        }
        #endif
    }

    @MainActor
    func testDrawerFixesOnlyHeaderAndSettingsAndScrollsEverythingElse() throws {
        #if os(macOS)
        let longProjects = (0..<24).map { index in
            let session = ProjectSessionSummary(
                id: "s-\(index)",
                projectId: "p-\(index)",
                title: "매우 긴 한국어 대화 제목 테스트 \(index)번 항목입니다",
                status: index == 0 ? "running" : "idle",
                pinnedAt: index == 0 ? "2026-12-29T00:00:00Z" : nil
            )
            return ProjectSummary(
                id: "p-\(index)",
                name: "아주 긴 한국어 프로젝트 이름 \(index)",
                path: "/tmp/p\(index)",
                activeSessions: index == 0 ? 1 : 0,
                needsYouCount: 0,
                cardState: index == 0 ? .working : .idle,
                sessions: [session]
            )
        }
        let bots = [
            BotSummary(
                id: "b1",
                slug: "cat",
                displayName: "한결",
                role: "assistant",
                state: .working,
                cardState: .working,
                autonomyLevel: 1,
                policyEpoch: 1,
                pendingApprovals: 0
            ),
            BotSummary(
                id: "b2",
                slug: "bear",
                displayName: "보리",
                role: "assistant",
                state: .idle,
                cardState: .idle,
                autonomyLevel: 1,
                policyEpoch: 1,
                pendingApprovals: 0
            )
        ]

        for size in [CGSize(width: 320, height: 568), CGSize(width: 390, height: 844), CGSize(width: 568, height: 320)] {
            for isEmpty in [false, true] {
                let screen = HostedScreen(
                    HomeQuickAccessSheet(
                        items: HomeQuickAccessItem.items(
                            unreadCount: 1,
                            qaPendingCount: 0,
                            estopActive: false,
                            activeHostLabel: "집 Mac"
                        ),
                        activeHostLabel: "집 Mac",
                        onSelect: { _ in },
                        onClose: {},
                        projects: isEmpty ? [] : longProjects,
                        onTarget: { _ in },
                        onOpenSession: { _, _ in },
                        onTogglePin: { _ in },
                        canEditWorkspace: true,
                        workspaceAvailable: true,
                        bots: isEmpty ? [] : bots
                    )
                    .frame(width: size.width, height: size.height)
                )
                defer { screen.close() }

                let header = try XCTUnwrap(screen.frame("home-drawer-header"), "missing header at \(size) empty=\(isEmpty)")
                let scroll = try XCTUnwrap(screen.frame("home-drawer-scroll"), "missing scroll at \(size) empty=\(isEmpty)")
                let settings = try XCTUnwrap(screen.frame("home-drawer-settings"), "missing settings at \(size) empty=\(isEmpty)")

                XCTAssertNil(screen.frame("home-drawer-halt"))
                XCTAssertNil(screen.element("conversation-filter-all") as AnyObject?)
                XCTAssertNil(screen.element("conversation-filter-waiting") as AnyObject?)
                XCTAssertGreaterThanOrEqual(header.height, AgentFlowComponentSize.controlMd)
                XCTAssertGreaterThanOrEqual(settings.height, AgentFlowComponentSize.controlLg)
                XCTAssertGreaterThan(scroll.height, 0)
                XCTAssertFalse(header.intersects(settings), "header=\(header) settings=\(settings) at \(size)")
                XCTAssertLessThanOrEqual(settings.maxY, header.minY + 0.5, "settings must stay below header at \(size)")
                XCTAssertLessThanOrEqual(scroll.maxY, header.minY + 0.5, "scroll must stay below header at \(size)")
                XCTAssertGreaterThanOrEqual(scroll.minY, settings.maxY - 0.5, "scroll must stay above settings at \(size)")
                if isEmpty {
                    XCTAssertNotNil(screen.element("home-drawer-tools-toggle") as AnyObject?)
                    if size.height >= 568 {
                        XCTAssertNotNil(screen.element("home-drawer-usage") as AnyObject?)
                        XCTAssertNotNil(screen.element("home-drawer-search") as AnyObject?)
                    }
                    if size.height >= 844, let usageFrame = screen.frame("home-drawer-usage") {
                        XCTAssertGreaterThanOrEqual(usageFrame.minY, settings.maxY - 0.5)
                        XCTAssertLessThanOrEqual(usageFrame.maxY, header.minY + 0.5)
                    }
                } else if size.height >= 568 {
                    XCTAssertNotNil(screen.element("home-drawer-bot-b1") as AnyObject?)
                    XCTAssertNotNil(screen.element("home-drawer-project-p-0") as AnyObject?)
                }
            }
        }
        #endif
    }

    @MainActor
    func testTopChromeSuppressesDuplicateConnectionButtonAndStartHasNoSubtitle() throws {
        #if os(macOS)
        let expiredPill = HomeConnectionPillState.resolve(
            isConnected: true,
            pendingConfirmations: 0,
            requiresRepair: true
        )
        let suppressedScreen = HostedScreen(
            HomeTopChrome(
                title: "새 대화",
                pillState: expiredPill,
                hasAttentionDot: false,
                estopActive: false,
                onOpenDrawer: {},
                onTapPill: {},
                suppressConnectionStatusButton: true
            )
            .frame(width: 390)
        )
        defer { suppressedScreen.close() }
        XCTAssertNil(suppressedScreen.frame("home-status-pill"))

        let standaloneScreen = HostedScreen(
            HomeTopChrome(
                title: "새 대화",
                pillState: expiredPill,
                hasAttentionDot: false,
                estopActive: false,
                onOpenDrawer: {},
                onTapPill: {},
                suppressConnectionStatusButton: false
            )
            .frame(width: 390)
        )
        defer { standaloneScreen.close() }
        XCTAssertNotNil(standaloneScreen.frame("home-status-pill"))

        let confirmationsPill = HomeConnectionPillState.resolve(
            isConnected: true,
            pendingConfirmations: 3,
            requiresRepair: false
        )
        let confirmationsDuringReconnect = HostedScreen(
            HomeTopChrome(
                title: "새 대화",
                pillState: confirmationsPill,
                hasAttentionDot: false,
                estopActive: false,
                onOpenDrawer: {},
                onTapPill: {},
                suppressConnectionStatusButton: true
            )
            .frame(width: 390)
        )
        defer { confirmationsDuringReconnect.close() }
        XCTAssertNotNil(confirmationsDuringReconnect.frame("home-status-pill"))

        let startScreen = HostedScreen(
            HomeStartSection(
                items: [],
                showStarters: false,
                idlePill: .resolveIdleBanner(isConnected: false, pendingConfirmations: 0),
                onTapPill: { _ in },
                onSelectStarter: { _ in }
            )
            .frame(width: 390, height: 420)
        )
        defer { startScreen.close() }
        XCTAssertNotNil(startScreen.element("home-start-title"))
        XCTAssertNil(startScreen.element("home-start-subtitle"))
        XCTAssertNotNil(startScreen.element("home-idle-pill"))
        #endif
    }

    @MainActor
    func testBoardSuppressesDuplicateErrorBannerWhenShellBannerActive() throws {
        #if os(macOS)
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let board = BoardStore(
            initialState: BoardState(hasLoaded: true, errorMessage: "연결이 끊겼습니다"),
            reducer: BoardReducer()
        ) { _, _ in }

        let suppressed = HostedScreen(
            BoardView(
                board: board,
                connection: connection,
                unreadCount: 0,
                estopActive: false,
                hasShellConnectionBanner: true,
                onOpenCard: { _ in },
                onOpenNotifications: {},
                onOpenHalt: {},
                onOpenSettings: {},
                onPair: {}
            )
            .frame(width: 390, height: 640)
        )
        defer { suppressed.close() }
        XCTAssertNil(suppressed.element("board-retry-button"))
        XCTAssertNil(suppressed.element("board-empty-message"))
        XCTAssertFalse(suppressed.shows("지금 확인할 항목이 없어요."))

        let standalone = HostedScreen(
            BoardView(
                board: board,
                connection: connection,
                unreadCount: 0,
                estopActive: false,
                hasShellConnectionBanner: false,
                onOpenCard: { _ in },
                onOpenNotifications: {},
                onOpenHalt: {},
                onOpenSettings: {},
                onPair: {}
            )
            .frame(width: 390, height: 640)
        )
        defer { standalone.close() }
        XCTAssertNotNil(standalone.element("board-retry-button"))
        #endif
    }

    @MainActor
    func testUsageShowsSingleNetworkBannerAndLandscapeHeaderDoesNotOverlap() throws {
        let profile = RemoteHostProfile(id: "h1", label: "집 Mac", baseURL: URL(string: "http://127.0.0.1:4317")!)
        let unpairedConnection = ConnectionStore(
            initialState: ConnectionState(profiles: [], activeProfileId: nil, requiresRepair: false),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let expiredConnection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id, requiresRepair: true),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let onlineConnection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id, requiresRepair: false),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let failedUsage = UsageStore(
            initialState: UsageState(overview: nil, isLoading: false, errorMessage: "네트워크 오류"),
            reducer: UsageReducer()
        ) { _, _ in }
        let cachedOverview = UsageOverview(
            rangeFrom: "2026-12-27",
            rangeTo: "2026-12-28",
            timezone: "Asia/Seoul",
            totalCostUsd: 1.0,
            averagePerDayUsd: 0.5,
            dailyUsd: [0.5, 0.5],
            dailyLabels: ["2026-12-27", "2026-12-28"],
            billedBySubscription: false,
            limits: [],
            budgets: [],
            totalTokens: 500
        )
        let cachedUsage = UsageStore(
            initialState: UsageState(overview: cachedOverview, isLoading: false, errorMessage: nil),
            reducer: UsageReducer()
        ) { _, _ in }

        #if os(macOS)
        var pairTapped = false
        let unpairedScreen = HostedScreen(
            NaraUsageSheetView(
                store: failedUsage,
                connection: unpairedConnection,
                isOnline: true,
                onPair: { pairTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { unpairedScreen.close() }
        XCTAssertNotNil(unpairedScreen.element("nara-usage-unpaired-note"))
        XCTAssertNotNil(unpairedScreen.element("nara-usage-pair-button"))
        XCTAssertNil(unpairedScreen.element("usage-retry-button"))
        XCTAssertNil(unpairedScreen.element("nara-usage-connection-expired"))
        XCTAssertFalse(unpairedScreen.shows("사용량을 불러오지 못했어요"))
        XCTAssertTrue(unpairedScreen.press("nara-usage-pair-button"))
        XCTAssertTrue(pairTapped)

        var reconnectTapped = false
        let expiredScreen = HostedScreen(
            NaraUsageSheetView(
                store: cachedUsage,
                connection: expiredConnection,
                isOnline: true,
                onReconnect: { reconnectTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { expiredScreen.close() }
        XCTAssertNotNil(expiredScreen.element("nara-usage-connection-expired"))
        XCTAssertNotNil(expiredScreen.element("nara-usage-reconnect-button"))
        XCTAssertNil(expiredScreen.element("nara-usage-offline-note"))
        XCTAssertNil(expiredScreen.element("usage-retry-button"))
        XCTAssertFalse(expiredScreen.isEnabled("nara-usage-refresh"))
        XCTAssertTrue(expiredScreen.press("nara-usage-reconnect-button"))
        XCTAssertTrue(reconnectTapped)

        let pushedUsageScreen = HostedScreen(
            UsageView(
                store: cachedUsage,
                connection: expiredConnection,
                isOnline: false,
                hasShellConnectionBanner: true,
                onPair: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { pushedUsageScreen.close() }
        XCTAssertNil(pushedUsageScreen.element("nara-usage-connection-expired"))
        XCTAssertNil(pushedUsageScreen.element("nara-usage-offline-note"))
        XCTAssertFalse(pushedUsageScreen.isEnabled("nara-usage-refresh"))

        let staleOverview = UsageOverview(
            rangeFrom: "2026-12-27",
            rangeTo: "2026-12-28",
            timezone: "Asia/Seoul",
            totalCostUsd: 1.0,
            averagePerDayUsd: 0.5,
            dailyUsd: [0.5, 0.5],
            dailyLabels: ["2026-12-27", "2026-12-28"],
            billedBySubscription: false,
            limits: [
                UsageLimitWindow(
                    id: "codex-5h",
                    label: "5시간",
                    status: .ok,
                    usedPercent: 40,
                    resetsAt: nil,
                    provider: "codex",
                    providerDisplayName: "Codex",
                    accountId: "acct-1",
                    accountLabel: "기본",
                    stale: true
                )
            ],
            budgets: [],
            totalTokens: 500
        )
        let staleUsage = UsageStore(
            initialState: UsageState(overview: staleOverview, isLoading: false, errorMessage: nil),
            reducer: UsageReducer()
        ) { _, _ in }
        let staleSuppressedScreen = HostedScreen(
            UsageView(
                store: staleUsage,
                connection: onlineConnection,
                isOnline: true,
                hasShellConnectionBanner: true,
                onPair: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { staleSuppressedScreen.close() }
        XCTAssertNil(staleSuppressedScreen.element("nara-usage-stale-banner"))
        XCTAssertFalse(staleSuppressedScreen.isEnabled("nara-usage-refresh"))

        let staleVisibleScreen = HostedScreen(
            UsageView(
                store: staleUsage,
                connection: onlineConnection,
                isOnline: true,
                hasShellConnectionBanner: false,
                onPair: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { staleVisibleScreen.close() }
        XCTAssertNotNil(staleVisibleScreen.element("nara-usage-stale-banner"))
        XCTAssertTrue(staleVisibleScreen.shows("집 Mac 한도를 새로고침하지 못했어요. 마지막으로 확인한 값을 보여 줘요."))

        var hostRetryTapped = false
        let sheetHostReconnecting = HostedScreen(
            NaraUsageSheetView(
                store: staleUsage,
                connection: onlineConnection,
                isOnline: true,
                hostLinkPhase: .reconnecting,
                hostLinkName: "집 Mac",
                onRetryConnection: { hostRetryTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { sheetHostReconnecting.close() }
        XCTAssertNotNil(sheetHostReconnecting.element("connection-offline-note"))
        XCTAssertNil(sheetHostReconnecting.element("nara-usage-stale-banner"))
        XCTAssertFalse(sheetHostReconnecting.isEnabled("nara-usage-refresh"))

        let sheetHostFailed = HostedScreen(
            NaraUsageSheetView(
                store: staleUsage,
                connection: onlineConnection,
                isOnline: true,
                hostLinkPhase: .failed,
                hostLinkName: "집 Mac",
                onRetryConnection: { hostRetryTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { sheetHostFailed.close() }
        XCTAssertNotNil(sheetHostFailed.element("connection-offline-note"))
        XCTAssertTrue(sheetHostFailed.press("connection-offline-retry"))
        XCTAssertTrue(hostRetryTapped)
        XCTAssertNil(sheetHostFailed.element("nara-usage-stale-banner"))
        XCTAssertFalse(sheetHostFailed.isEnabled("nara-usage-refresh"))

        let pushedUsageServerError = HostedScreen(
            UsageView(
                store: failedUsage,
                connection: onlineConnection,
                isOnline: true,
                hasShellConnectionBanner: false,
                onPair: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { pushedUsageServerError.close() }
        XCTAssertTrue(pushedUsageServerError.shows("사용량을 불러오지 못했어요"))
        XCTAssertNotNil(pushedUsageServerError.element("usage-retry-button"))

        let emptyUsage = UsageStore(
            initialState: UsageState(overview: nil, isLoading: false, errorMessage: nil),
            reducer: UsageReducer()
        ) { _, _ in }
        let pushedUsageEmpty = HostedScreen(
            UsageView(
                store: emptyUsage,
                connection: onlineConnection,
                isOnline: true,
                hasShellConnectionBanner: false,
                onPair: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { pushedUsageEmpty.close() }
        XCTAssertTrue(pushedUsageEmpty.shows("아직 확인된 사용량이 없어요"))

        var pushedPairTapped = false
        let pushedUsageUnpaired = HostedScreen(
            UsageView(
                store: failedUsage,
                connection: unpairedConnection,
                isOnline: true,
                hasShellConnectionBanner: true,
                onPair: { pushedPairTapped = true }
            )
            .frame(width: 390, height: 700)
        )
        defer { pushedUsageUnpaired.close() }
        XCTAssertNotNil(pushedUsageUnpaired.element("nara-usage-unpaired-note"))
        XCTAssertNotNil(pushedUsageUnpaired.element("nara-usage-pair-button"))
        XCTAssertTrue(pushedUsageUnpaired.press("nara-usage-pair-button"))
        XCTAssertTrue(pushedPairTapped)

        var offlineRetryTapped = false
        let offlineScreen = HostedScreen(
            NaraUsageSheetView(
                store: failedUsage,
                connection: onlineConnection,
                isOnline: false,
                onRetryConnection: { offlineRetryTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { offlineScreen.close() }
        XCTAssertNil(offlineScreen.element("nara-usage-connection-expired"))
        XCTAssertNotNil(offlineScreen.element("nara-usage-offline-note"))
        XCTAssertTrue(offlineScreen.shows("연결이 끊겨서 사용량을 불러오지 못했어요."))
        XCTAssertFalse(offlineScreen.shows("마지막으로 받은 값을 보여 줘요."))
        XCTAssertNotNil(offlineScreen.element("usage-retry-button"))
        XCTAssertFalse(offlineScreen.shows("사용량을 불러오지 못했어요"))
        XCTAssertTrue(offlineScreen.press("usage-retry-button"))
        XCTAssertTrue(offlineRetryTapped)

        var cachedOfflineRetryTapped = false
        let cachedOfflineScreen = HostedScreen(
            NaraUsageSheetView(
                store: cachedUsage,
                connection: onlineConnection,
                isOnline: false,
                onRetryConnection: { cachedOfflineRetryTapped = true },
                onClose: {}
            )
            .frame(width: 390, height: 700)
        )
        defer { cachedOfflineScreen.close() }
        XCTAssertNotNil(cachedOfflineScreen.element("nara-usage-offline-note"))
        XCTAssertTrue(cachedOfflineScreen.shows("연결이 끊겨서 마지막으로 받은 값을 보여 줘요."))
        XCTAssertNotNil(cachedOfflineScreen.element("usage-retry-button"))
        XCTAssertFalse(cachedOfflineScreen.isEnabled("nara-usage-refresh"))
        XCTAssertTrue(cachedOfflineScreen.press("usage-retry-button"))
        XCTAssertTrue(cachedOfflineRetryTapped)

        let landscapeScreen = HostedScreen(
            NaraUsageSheetView(store: failedUsage, connection: onlineConnection, isOnline: true, onClose: {})
                .environment(\.naraIsCompactLandscape, true)
                .frame(width: 568, height: 320)
        )
        defer { landscapeScreen.close() }
        let back = try XCTUnwrap(landscapeScreen.frame("nara-usage-back"))
        let tabs = try XCTUnwrap(landscapeScreen.frame("nara-usage-tabs"))
        let filter = try XCTUnwrap(landscapeScreen.frame("nara-usage-filter-toggle"))
        let limitsTab = try XCTUnwrap(landscapeScreen.frame("nara-usage-tab-limits"))
        XCTAssertGreaterThanOrEqual(limitsTab.height, AgentFlowComponentSize.controlMd)
        XCTAssertFalse(back.intersects(tabs), "back=\(back) tabs=\(tabs)")
        XCTAssertFalse(tabs.intersects(filter), "tabs=\(tabs) filter=\(filter)")
        XCTAssertEqual(back.midY, tabs.midY, accuracy: 6.0)
        XCTAssertEqual(tabs.midY, filter.midY, accuracy: 6.0)
        #endif
    }

    @MainActor
    func testEvidenceAndBriefingSuppressDuplicateErrorBannerWhenShellBannerActive() throws {
        #if os(macOS)
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        let connection = ConnectionStore(
            initialState: ConnectionState(profiles: [profile], activeProfileId: profile.id, requiresRepair: true),
            reducer: ConnectionReducer()
        ) { _, _ in }
        let projects = ProjectsStore(
            initialState: ProjectsState(errorMessage: "서버 연결 실패"),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let orchestrator = OrchestratorStore(
            initialState: OrchestratorState(
                sessionId: "s1",
                messages: [OrchestratorMessage(id: "u1", role: .user, text: "안녕", timestamp: Date())],
                errorMessage: "서버 연결 실패"
            ),
            reducer: OrchestratorReducer()
        ) { _, _ in }

        let evidenceSuppressed = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                hasShellConnectionBanner: true,
                onOpen: { _ in },
                onPair: {}
            )
            .frame(width: 390, height: 640)
        )
        defer { evidenceSuppressed.close() }
        XCTAssertFalse(evidenceSuppressed.shows("프로젝트를 불러오지 못했습니다"))
        XCTAssertNil(evidenceSuppressed.element("projects-empty-message"))
        XCTAssertFalse(evidenceSuppressed.shows("+로 프로젝트를 추가하세요."))

        let evidenceStandalone = HostedScreen(
            EvidenceListView(
                board: board,
                selectedProjectId: .constant(nil),
                projects: projects,
                connection: connection,
                hasShellConnectionBanner: false,
                onOpen: { _ in },
                onPair: {}
            )
            .frame(width: 390, height: 640)
        )
        defer { evidenceStandalone.close() }
        XCTAssertTrue(evidenceStandalone.shows("프로젝트를 불러오지 못했습니다"))

        let briefingSuppressed = HostedScreen(
            BriefingView(
                board: board,
                orchestrator: orchestrator,
                connection: connection,
                hasShellConnectionBanner: true
            )
            .frame(width: 390, height: 640)
        )
        defer { briefingSuppressed.close() }
        XCTAssertFalse(briefingSuppressed.shows("서버 연결 실패"))

        let briefingStandalone = HostedScreen(
            BriefingView(
                board: board,
                orchestrator: orchestrator,
                connection: connection,
                hasShellConnectionBanner: false
            )
            .frame(width: 390, height: 640)
        )
        defer { briefingStandalone.close() }
        XCTAssertTrue(briefingStandalone.shows("서버 연결 실패"))
        #endif
    }

    @MainActor
    func testUsageTokensTabShowsHonestFootnoteWhenMultipleAccountsExist() throws {
        let multiAccountOverview = UsageOverview(
            rangeFrom: "2026-12-27",
            rangeTo: "2026-12-28",
            timezone: "Asia/Seoul",
            totalCostUsd: 1.5,
            averagePerDayUsd: 0.75,
            dailyUsd: [1.0, 0.5],
            dailyLabels: ["2026-12-27", "2026-12-28"],
            billedBySubscription: false,
            limits: [],
            budgets: [],
            totalTokens: 1500,
            fullDailyUsd: [1.0, 0.5],
            fullDailyTokens: [1000, 500],
            fullDailyLabels: ["2026-12-27", "2026-12-28"],
            providerSeries: [
                UsageSeriesBreakdown(
                    id: "provider:p1",
                    key: "p1",
                    label: "Provider One",
                    provider: "p1",
                    costUsd: 1.5,
                    tokens: 1500,
                    dailyCostUsd: [1.0, 0.5],
                    dailyTokens: [1000, 500]
                )
            ],
            providerSummaries: [
                UsageProviderAccountSummary(id: "p1:a1", provider: "p1", accountId: "a1", displayName: "Provider One"),
                UsageProviderAccountSummary(id: "p1:a2", provider: "p1", accountId: "a2", displayName: "Provider One")
            ]
        )
        let usage = UsageStore(
            initialState: UsageState(overview: multiAccountOverview, isLoading: false, errorMessage: nil),
            reducer: UsageReducer()
        ) { _, _ in }

        #if os(macOS)
        let screen = HostedScreen(
            NaraUsageContentView(
                store: usage,
                isOnline: true,
                selectedTab: .constant(.tokens),
                selectedRange: .constant(.week),
                selectedHostId: .constant(nil),
                selectedProvider: .constant(nil),
                showsEmbeddedTabBar: false
            )
            .frame(width: 390, height: 640)
        )
        defer { screen.close() }
        XCTAssertNotNil(screen.element("nara-usage-account-breakdown-unavailable"))
        #endif
    }

    @MainActor
    func testOpeningSettingsAndUsagePreservesSelectedTabAndDraft() {
        let router = AppRouter()
        let orchestrator = OrchestratorStore(
            initialState: OrchestratorState(composerText: "작성 중인 초안"),
            reducer: OrchestratorReducer()
        ) { _, _ in }

        router.selectedTab = .confirmations
        router.push(.settings)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.closeSettings()
        XCTAssertEqual(router.selectedTab, .confirmations)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .tabs)
        XCTAssertEqual(orchestrator.state.composerText, "작성 중인 초안")

        router.selectedTab = .projects
        router.projectDetailId = "proj-1"
        router.push(.settings)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.isUsagePresented = true
        XCTAssertTrue(router.isUsagePresented)
        router.isUsagePresented = false
        XCTAssertEqual(router.projectsPath, [.settings])
        XCTAssertEqual(router.projectDetailId, "proj-1")
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)

        router.push(.usage)
        XCTAssertEqual(router.shellVisibility(layout: .phone, keyboardVisible: false), .hidden)
        router.pop()
        XCTAssertEqual(router.projectsPath, [.settings])
        router.closeSettings()
        XCTAssertEqual(router.selectedTab, .projects)
        XCTAssertEqual(router.projectDetailId, "proj-1")
        XCTAssertEqual(orchestrator.state.composerText, "작성 중인 초안")
    }

    @MainActor
    func testDrawerScrollEdgeFadeFollowsOverflowAndOffset() {
        let unmeasured = HomeQuickAccessSheet.scrollEdgeFadeState(viewportHeight: 0, contentFrame: .zero)
        XCTAssertFalse(unmeasured.showsTop)
        XCTAssertFalse(unmeasured.showsBottom)

        let fitting = HomeQuickAccessSheet.scrollEdgeFadeState(
            viewportHeight: 600,
            contentFrame: CGRect(x: 0, y: 0, width: 280, height: 420)
        )
        XCTAssertFalse(fitting.showsTop)
        XCTAssertFalse(fitting.showsBottom)

        let topOfOverflow = HomeQuickAccessSheet.scrollEdgeFadeState(
            viewportHeight: 320,
            contentFrame: CGRect(x: 0, y: 0, width: 280, height: 900)
        )
        XCTAssertFalse(topOfOverflow.showsTop)
        XCTAssertTrue(topOfOverflow.showsBottom)

        let middleOfOverflow = HomeQuickAccessSheet.scrollEdgeFadeState(
            viewportHeight: 320,
            contentFrame: CGRect(x: 0, y: -120, width: 280, height: 900)
        )
        XCTAssertTrue(middleOfOverflow.showsTop)
        XCTAssertTrue(middleOfOverflow.showsBottom)

        let bottomOfOverflow = HomeQuickAccessSheet.scrollEdgeFadeState(
            viewportHeight: 320,
            contentFrame: CGRect(x: 0, y: -580, width: 280, height: 900)
        )
        XCTAssertTrue(bottomOfOverflow.showsTop)
        XCTAssertFalse(bottomOfOverflow.showsBottom)

        let metrics = DrawerScrollMetricsBox()
        metrics.viewportHeight = 320
        metrics.contentFrame = CGRect(x: 0, y: 0, width: 280, height: 900)
        let first = metrics.nextEdgeFades()
        metrics.contentFrame = CGRect(x: 0, y: -1, width: 280, height: 900)
        let stillTop = metrics.nextEdgeFades()
        XCTAssertEqual(first.showsTop, stillTop.showsTop)
        XCTAssertEqual(first.showsBottom, stillTop.showsBottom)
        metrics.contentFrame = CGRect(x: 0, y: -40, width: 280, height: 900)
        let scrolled = metrics.nextEdgeFades()
        XCTAssertTrue(scrolled.showsTop)
        XCTAssertTrue(scrolled.showsBottom)
    }

    @MainActor
    func testTabBarBadgeOffsetClearsShieldForMultiDigitCounts() {
        let one = AgentFlowTabBar.badgeHorizontalOffset(for: 3, isPhone: true)
        let two = AgentFlowTabBar.badgeHorizontalOffset(for: 12, isPhone: true)
        let three = AgentFlowTabBar.badgeHorizontalOffset(for: 120, isPhone: true)
        XCTAssertLessThan(one, two)
        XCTAssertLessThan(two, three)
        XCTAssertLessThan(
            AgentFlowTabBar.badgeHorizontalOffset(for: 3, isPhone: true),
            AgentFlowTabBar.badgeHorizontalOffset(for: 3, isPhone: false)
        )
    }

    @MainActor
    func testUsageRowsFlowOntoMultipleLinesWithoutOverflowingNarrowCard() throws {
        #if os(macOS)
        let now = Date()
        let lowWindow = UsageLimitWindow(
            id: "codex-low",
            label: "5시간 긴 한글 한도 창 이름 테스트",
            status: .warning,
            usedPercent: 88,
            resetsAt: now.addingTimeInterval(3600),
            windowMinutes: 300,
            provider: "codex",
            providerDisplayName: "Codex",
            accountId: "a1",
            accountLabel: "아주 긴 한국어 계정 이름 테스트",
            rawLabel: "5시간 긴 한글 한도 창 이름 테스트"
        )
        let outAccount = NaraUsageAccountGroup(
            id: "codex:a2",
            accountId: "a2",
            accountLabel: "두 번째 아주 긴 한국어 계정 이름",
            hostLabel: "집에 있는 아주 긴 이름의 Mac Studio",
            windows: [
                UsageLimitWindow(
                    id: "codex-out",
                    label: "이번 주",
                    status: .limited,
                    usedPercent: 100,
                    resetsAt: nil,
                    provider: "codex",
                    accountId: "a2"
                )
            ]
        )

        let wideLimit = HostedScreen(
            NaraUsageLimitRow(window: lowWindow, warnRemainingPercent: 20, now: now)
                .frame(width: 420),
            width: 440,
            height: 200
        )
        defer { wideLimit.close() }
        let narrowLimit = HostedScreen(
            NaraUsageLimitRow(window: lowWindow, warnRemainingPercent: 20, now: now)
                .frame(width: 160),
            width: 200,
            height: 260
        )
        defer { narrowLimit.close() }

        let wideLimitFrame = try XCTUnwrap(wideLimit.frame("nara-usage-limit-codex-low"))
        let narrowLimitFrame = try XCTUnwrap(narrowLimit.frame("nara-usage-limit-codex-low"))
        XCTAssertGreaterThan(narrowLimitFrame.height, wideLimitFrame.height)
        XCTAssertLessThanOrEqual(narrowLimitFrame.width, 161)

        let wideAccount = HostedScreen(
            NaraUsageAccountAccordionRow(account: outAccount, warnRemainingPercent: 20, isExpanded: false) {}
                .frame(width: 520),
            width: 560,
            height: 200
        )
        defer { wideAccount.close() }
        let narrowAccount = HostedScreen(
            NaraUsageAccountAccordionRow(account: outAccount, warnRemainingPercent: 20, isExpanded: false) {}
                .frame(width: 160),
            width: 200,
            height: 260
        )
        defer { narrowAccount.close() }

        let wideAccountFrame = try XCTUnwrap(wideAccount.frame("nara-usage-account-toggle-codex:a2"))
        let narrowAccountFrame = try XCTUnwrap(narrowAccount.frame("nara-usage-account-toggle-codex:a2"))
        XCTAssertGreaterThan(narrowAccountFrame.height, wideAccountFrame.height)
        XCTAssertLessThanOrEqual(narrowAccountFrame.width, 161)
        #endif
    }

    @MainActor
    func testSettingsSearchBarHeightUnchangedWhenQueryEntered() throws {
        #if os(macOS)
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let settings = SettingsView(
            connection: connection,
            onOpenUsage: {},
            onOpenIncidents: {},
            onOpenCapabilities: {},
            onOpenResultCodes: {},
            onOpenDesignReference: { _ in },
            onPair: {}
        )
        let router = AppRouter()
        let emptyScreen = HostedScreen(
            NavigationStack { SettingsHub(settings: settings, router: router) }
                .frame(width: 390, height: 600),
            width: 390,
            height: 600
        )
        defer { emptyScreen.close() }
        let queryScreen = HostedScreen(
            NavigationStack { SettingsHub(settings: settings, router: router, initialQuery: "화면") }
                .frame(width: 390, height: 600),
            width: 390,
            height: 600
        )
        defer { queryScreen.close() }

        let windowClass: AnyClass? = NSClassFromString("NSWindow")
        let valueSelector = NSSelectorFromString("accessibilityValue")
        let titleSelector = NSSelectorFromString("accessibilityTitle")
        func matchesText(_ object: AnyObject, _ expected: String) -> Bool {
            if object.accessibilityLabel?() == expected { return true }
            if object.responds(to: valueSelector),
               (object.perform(valueSelector)?.takeUnretainedValue() as? String) == expected {
                return true
            }
            if object.responds(to: titleSelector),
               (object.perform(titleSelector)?.takeUnretainedValue() as? String) == expected {
                return true
            }
            return false
        }
        func findElement(in screen: HostedScreen, matching predicate: (AnyObject) -> Bool) -> AnyObject? {
            guard var root = screen.element("settings-header-title") as AnyObject? else { return nil }
            while let parent = root.accessibilityParent?() {
                if let windowClass, (root as? NSObject)?.isKind(of: windowClass) == true { break }
                root = parent as AnyObject
            }
            var queue: [Any] = [root]
            while !queue.isEmpty {
                let next = queue.removeFirst() as AnyObject
                if predicate(next) { return next }
                queue += next.accessibilityChildren?() ?? []
            }
            return nil
        }

        XCTAssertNil(findElement(in: emptyScreen) { matchesText($0, "검색어 지우기") })
        let beforeSection = try XCTUnwrap(findElement(in: emptyScreen) { matchesText($0, "나") })
        let beforeMaxY = try XCTUnwrap(beforeSection.accessibilityFrame?().maxY)

        let clearButton = try XCTUnwrap(findElement(in: queryScreen) { matchesText($0, "검색어 지우기") })
        let clearFrame = try XCTUnwrap(clearButton.accessibilityFrame?())
        XCTAssertEqual(clearFrame.height, AgentFlowComponentSize.controlMd, accuracy: 0.5)

        let afterSection = try XCTUnwrap(findElement(in: queryScreen) { matchesText($0, "개인 설정") })
        let afterMaxY = try XCTUnwrap(afterSection.accessibilityFrame?().maxY)
        XCTAssertEqual(beforeMaxY, afterMaxY, accuracy: 0.5)
        #endif
    }

    #if os(macOS)
    @MainActor
    private static func staticTextValues(in screen: HostedScreen) -> [String] {
        guard let root = screen.element("main-tab-home") else { return [] }
        let bar = (root as AnyObject).accessibilityParent?() ?? root
        let valueSelector = NSSelectorFromString("accessibilityValue")
        var result: [String] = []
        var queue: [Any] = [bar]
        while !queue.isEmpty {
            let next = queue.removeFirst() as AnyObject
            if next.accessibilityRole?() == .staticText,
               next.responds(to: valueSelector),
               let value = next.perform(valueSelector)?.takeUnretainedValue() as? String {
                result.append(value)
            }
            queue += next.accessibilityChildren?() ?? []
        }
        return result
    }
    #endif
}
