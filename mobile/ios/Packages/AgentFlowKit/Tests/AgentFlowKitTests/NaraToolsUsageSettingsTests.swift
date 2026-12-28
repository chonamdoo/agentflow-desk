@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

final class NaraToolsUsageSettingsTests: XCTestCase {
    @MainActor
    func testObservedLimitedAndExceededUsageUseReadyOrOfflineNeverFailed() {
        let limitedWindow = UsageLimitWindow(
            id: "claude-5h",
            label: "5시간 한도",
            status: .limited,
            usedPercent: 100,
            resetsAt: Date(timeIntervalSince1970: 1_800_000_000)
        )
        XCTAssertEqual(UsageView.limitLoadState(window: limitedWindow, isStale: false), .ready)
        XCTAssertFalse(UsageView.limitLoadState(window: limitedWindow, isStale: false).isFailed)
        XCTAssertEqual(UsageView.limitLoadState(window: limitedWindow, isStale: true), .offline)
        XCTAssertEqual(UsageView.limitStatusLabel(limitedWindow.status), "한도 도달")
        XCTAssertEqual(UsageView.limitPresentation(for: limitedWindow).trailing, "0% 남음")
        XCTAssertEqual(UsageView.limitPresentation(for: limitedWindow).fraction, 0)
        XCTAssertEqual(UsageView.limitStatusTone(for: limitedWindow), .failed)
        XCTAssertEqual(NaraNum.displayText(value: "100", failed: UsageView.limitLoadState(window: limitedWindow).isFailed), "100")

        let exceededBudget = UsageBudgetRow(
            id: "b-1",
            scopeName: "전체",
            isDaily: false,
            warnAtPercent: 80,
            state: .exceeded,
            spentUsd: 120,
            limitUsd: 100
        )
        XCTAssertEqual(UsageView.budgetLoadState(budget: exceededBudget, isStale: false), .ready)
        XCTAssertFalse(UsageView.budgetLoadState(budget: exceededBudget, isStale: false).isFailed)
        XCTAssertEqual(UsageView.budgetLoadState(budget: exceededBudget, isStale: true), .offline)
        XCTAssertGreaterThanOrEqual(exceededBudget.fraction, 1.0)

        let unknownWindow = UsageLimitWindow(
            id: "codex-unknown",
            label: "주간 한도",
            status: .ok,
            usedPercent: nil,
            resetsAt: nil
        )
        XCTAssertEqual(UsageView.limitLoadState(window: unknownWindow, isStale: false, hasLoadError: true), .failed)
        XCTAssertEqual(UsageView.limitStatusLabel(for: unknownWindow), "미확인")
        XCTAssertEqual(UsageView.limitStatusTone(for: unknownWindow), .idle)
        XCTAssertEqual(NaraNum.displayText(value: nil, failed: true), NaraCopy.loadFailed)

        let zeroRemainingWarning = UsageLimitWindow(
            id: "claude-warn-zero",
            label: "5시간 한도",
            status: .warning,
            usedPercent: 100,
            resetsAt: nil
        )
        XCTAssertTrue(UsageView.isWindowAtLimit(zeroRemainingWarning))
        XCTAssertEqual(UsageView.limitStatusTone(for: zeroRemainingWarning), .failed)

        let partialWarning = UsageLimitWindow(
            id: "claude-warn-12",
            label: "5시간 한도",
            status: .warning,
            usedPercent: 88,
            resetsAt: nil
        )
        XCTAssertFalse(UsageView.isWindowAtLimit(partialWarning))
        XCTAssertEqual(UsageView.limitStatusTone(for: partialWarning), .idle)

        let okBudget = UsageBudgetRow(
            id: "b-ok",
            scopeName: "프로젝트",
            isDaily: true,
            warnAtPercent: 80,
            state: .ok,
            spentUsd: 6,
            limitUsd: 10
        )
        let okPresentation = UsageView.budgetPresentation(for: okBudget)
        XCTAssertEqual(okPresentation.remainingFraction, 0.4, accuracy: 0.0001)
        XCTAssertFalse(okPresentation.isAtLimit)
        XCTAssertEqual(UsageView.budgetStatusTone(.ok), .idle)
        XCTAssertEqual(UsageView.budgetStatusTone(.warning), .idle)
        XCTAssertEqual(UsageView.budgetStatusTone(.exceeded), .failed)
        XCTAssertTrue(UsageView.budgetPresentation(for: exceededBudget).isAtLimit)
        XCTAssertEqual(UsageView.budgetPresentation(for: exceededBudget).remainingFraction, 0)
    }

    func testElapsedAndResetLabelsSwitchUnitsAtTheirBoundaries() {
        XCTAssertEqual(
            [40, 59.9, 60, 760, 3_599, 3_600, 20_820].map(DurationCopy.elapsed),
            ["40초", "59초", "1분 0초", "12분 40초", "59분 59초", "1시간 0분", "5시간 47분"]
        )
        let now = Date(timeIntervalSince1970: 1_800_000_000)
        XCTAssertEqual(
            [-1, 0, 30, 60, 3_600, 27_660, 86_400, 212_400].map { DurationCopy.untilReset(now.addingTimeInterval($0), now: now) },
            [
                "초기화 시각이 지났어요", "초기화 시각이 지났어요", "곧 초기화", "1분 뒤 초기화",
                "1시간 뒤 초기화", "7시간 41분 뒤 초기화", "1일 뒤 초기화", "2일 11시간 뒤 초기화"
            ]
        )
    }

    func testCompactionSettingsDTODecodesDefaultsAndOmitsMissingSection() throws {
        let withCompaction = """
        { "compaction": { "autoCompactThresholdPercent": 80, "idleCompactEnabled": true, "idleCompactMinUsedPercent": 65 } }
        """.data(using: .utf8)!
        let decoded = try JSONDecoder().decode(DeskSettingsDTO.self, from: withCompaction)
        XCTAssertEqual(decoded.compaction?.autoCompactThresholdPercent, 80)
        XCTAssertEqual(decoded.compaction?.idleCompactEnabled, true)
        XCTAssertEqual(decoded.compaction?.idleCompactMinUsedPercent, 65)

        let withoutCompaction = "{}".data(using: .utf8)!
        let missing = try JSONDecoder().decode(DeskSettingsDTO.self, from: withoutCompaction)
        XCTAssertNil(missing.compaction)

        let patch = IdleCompactionPatchRequestDTO(enabled: false, minUsedPercent: 50)
        let encoded = try JSONEncoder().encode(patch)
        let obj = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        let compaction = try XCTUnwrap(obj["compaction"] as? [String: Any])
        XCTAssertEqual(compaction["idleCompactEnabled"] as? Bool, false)
        XCTAssertEqual(compaction["idleCompactMinUsedPercent"] as? Int, 50)
    }

    @MainActor
    func testSingleSlotAlertCoordinatorRejectsConcurrentAlertAndClearsOnDismiss() {
        let coordinator = NaraSheetCoordinator()
        let first = NaraAlertModel(
            id: "registered-host-delete-a",
            title: "컴퓨터 삭제",
            message: "첫 번째 알럿",
            primaryLabel: "삭제",
            secondaryLabel: "취소"
        )
        let second = NaraAlertModel(
            id: "settings-disconnect-confirm",
            title: "연결 해제",
            message: "두 번째 알럿",
            primaryLabel: "해제",
            secondaryLabel: "취소"
        )
        XCTAssertTrue(coordinator.presentAlert(first))
        XCTAssertFalse(coordinator.presentAlert(second))
        XCTAssertEqual(coordinator.activeAlert?.id, first.id)

        coordinator.dismissAlert()
        XCTAssertTrue(coordinator.presentAlert(second))
        XCTAssertEqual(coordinator.activeAlert?.id, second.id)
    }

    @MainActor
    func testAlertPresenterResetsCallerTriggerOnSlotRejectionAndAllowsRetryAfterDismiss() {
        let coordinator = NaraSheetCoordinator()
        let first = NaraAlertModel(
            id: "first-alert",
            title: "기존 알럿",
            message: "슬롯 점유 중",
            primaryLabel: "확인"
        )
        let second = NaraAlertModel(
            id: "settings-disconnect-confirm",
            title: "연결 해제",
            message: "재시도 대상",
            primaryLabel: "해제",
            secondaryLabel: "취소"
        )
        XCTAssertTrue(coordinator.presentAlert(first))
        var callerTrigger = true
        NaraSingleSlotAlertPresenter.sync(
            oldValue: nil,
            newValue: second,
            coordinator: coordinator,
            onRejected: { callerTrigger = false }
        )
        XCTAssertFalse(callerTrigger)
        XCTAssertEqual(coordinator.activeAlert?.id, first.id)

        coordinator.dismissAlert()
        callerTrigger = true
        NaraSingleSlotAlertPresenter.sync(
            oldValue: nil,
            newValue: second,
            coordinator: coordinator,
            onRejected: { callerTrigger = false }
        )
        XCTAssertTrue(callerTrigger)
        XCTAssertEqual(coordinator.activeAlert?.id, second.id)
    }

    @MainActor
    func testSingleSlotSheetCoordinatorRejectsNestedSheetInToolsAndSettings() {
        let coordinator = NaraSheetCoordinator()
        XCTAssertTrue(NaraSheetSlotHelper.acquire(id: "settings-quiet-hours", coordinator: coordinator))
        XCTAssertFalse(NaraSheetSlotHelper.acquire(id: "account-troubleshoot", coordinator: coordinator))
        XCTAssertEqual(coordinator.rejectedNestedSheetCount, 1)
        NaraSheetSlotHelper.release(id: "settings-quiet-hours", coordinator: coordinator)
        XCTAssertTrue(NaraSheetSlotHelper.acquire(id: "account-troubleshoot", coordinator: coordinator))
        NaraSheetSlotHelper.release(id: "account-troubleshoot", coordinator: coordinator)
        XCTAssertNil(coordinator.activeSheetId)
    }

    @MainActor
    func testLimitNoticeRetriesAcquiringSlotWhenPriorSheetDismisses() {
        let coordinator = NaraSheetCoordinator()
        XCTAssertTrue(coordinator.presentSheet(id: "settings-quiet-hours"))

        var ownedSheetId: String?
        AccountFailoverLimitSheetHost.syncPending(
            activeNoticeId: "limit-claude",
            coordinator: coordinator,
            ownedLimitSheetId: &ownedSheetId
        )
        XCTAssertNil(ownedSheetId)
        XCTAssertEqual(coordinator.activeSheetId, "settings-quiet-hours")

        coordinator.dismissSheet(id: "settings-quiet-hours")
        AccountFailoverLimitSheetHost.syncPending(
            activeNoticeId: "limit-claude",
            coordinator: coordinator,
            ownedLimitSheetId: &ownedSheetId
        )
        XCTAssertEqual(ownedSheetId, "account-limit-notice-limit-claude")
        XCTAssertEqual(coordinator.activeSheetId, "account-limit-notice-limit-claude")

        AccountFailoverLimitSheetHost.syncPending(
            activeNoticeId: nil,
            coordinator: coordinator,
            ownedLimitSheetId: &ownedSheetId
        )
        XCTAssertNil(ownedSheetId)
        XCTAssertNil(coordinator.activeSheetId)
    }

    @MainActor
    func testHostModeBannerExposesBothResumeAndDetailForStandardScope() {
        #if os(macOS)
        let state = HostModeState(
            status: HostStatus(mode: .bootHold, headlessHost: true, canResume: true, instanceId: "i1"),
            sessionScope: .standard
        )
        var resumed = false
        var openedDetail = false
        let screen = HostedScreen(
            HostModeBannerView(
                state: state,
                onResume: { resumed = true },
                onOpenDetail: { openedDetail = true }
            )
            .frame(width: 320)
        )
        defer { screen.close() }
        XCTAssertTrue(screen.press("host-boot-hold-resume-button"))
        XCTAssertTrue(resumed)
        XCTAssertTrue(screen.press("host-boot-hold-detail-button"))
        XCTAssertTrue(openedDetail)
        #endif
    }

    @MainActor
    func testBoardHeaderHidesHaltButtonWhenIdleAndAlignsNotificationsAt320pt() throws {
        #if os(macOS)
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        let screen = HostedScreen(
            BoardView(
                board: board,
                connection: connection,
                unreadCount: 3,
                estopActive: false,
                onOpenCard: { _ in },
                onOpenNotifications: {},
                onOpenHalt: {},
                onOpenSettings: {},
                onPair: {}
            )
            .frame(width: 320, height: 640)
        )
        defer { screen.close() }
        XCTAssertNil(screen.frame("board-global-halt"))
        let filterFrame = try XCTUnwrap(screen.frame("board-filter-button"))
        let content = screen.contentFrame
        XCTAssertEqual(content.maxX - filterFrame.maxX, AgentFlowSpace.u2, accuracy: 1.0)
        XCTAssertEqual(content.maxY - filterFrame.midY, 24, accuracy: 2.0)
        #endif
    }

    @MainActor
    func testBoardHeaderShowsEstopHaltButtonWithoutOverlapAndOpensHaltAt320pt() throws {
        #if os(macOS)
        let board = BoardStore(initialState: BoardState(), reducer: BoardReducer()) { _, _ in }
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        var openedHalt = false
        let screen = HostedScreen(
            BoardView(
                board: board,
                connection: connection,
                unreadCount: 3,
                estopActive: true,
                onOpenCard: { _ in },
                onOpenNotifications: {},
                onOpenHalt: { openedHalt = true },
                onOpenSettings: {},
                onPair: {}
            )
            .frame(width: 320, height: 640)
        )
        defer { screen.close() }
        let filterFrame = try XCTUnwrap(screen.frame("board-filter-button"))
        let haltFrame = try XCTUnwrap(screen.frame("board-global-halt"))
        XCTAssertFalse(filterFrame.intersects(haltFrame), "filter=\(filterFrame) halt=\(haltFrame)")
        XCTAssertLessThanOrEqual(haltFrame.maxX, filterFrame.minX, "filter=\(filterFrame) halt=\(haltFrame)")
        let haltElement = try XCTUnwrap(screen.element("board-global-halt") as AnyObject?)
        XCTAssertEqual(haltElement.accessibilityLabel?(), "전체 정지 중")
        let content = screen.contentFrame
        XCTAssertEqual(content.maxX - filterFrame.maxX, AgentFlowSpace.u2, accuracy: 1.0)
        XCTAssertEqual(content.maxY - filterFrame.midY, 24, accuracy: 2.0)
        XCTAssertEqual(content.maxY - haltFrame.midY, 24, accuracy: 2.0)
        XCTAssertTrue(screen.press("board-global-halt"))
        XCTAssertTrue(openedHalt)
        #endif
    }

    @MainActor
    func testPairingRelaunchGuideOverlayWorksWhilePairingSheetOwnsSlot() {
        let coordinator = NaraSheetCoordinator()
        XCTAssertTrue(coordinator.presentSheet(id: "pairing"))
        coordinator.pushOverlay(id: "pairing-relaunch-guide")
        XCTAssertEqual(coordinator.activeSheetId, "pairing")
        XCTAssertEqual(coordinator.topOverlayId, "pairing-relaunch-guide")
        coordinator.popOverlay(id: "pairing-relaunch-guide")
        XCTAssertNil(coordinator.topOverlayId)
        XCTAssertEqual(coordinator.activeSheetId, "pairing")
    }

    @MainActor
    func testReconnectionNoteAndCompactUsageSheetRenderAt320ptWithoutError() throws {
        #if os(macOS)
        let noteView = NaraReconnectionNote(onReconnect: {})
            .frame(width: 320)
        let noteHost = NSHostingView(rootView: noteView)
        XCTAssertEqual(noteHost.fittingSize.width, 320, accuracy: 1.0)

        let usage = ComposerUsage(
            model: "claude-sonnet",
            usageStatus: "reported",
            usedTokens: 120_000,
            remainingTokens: 80_000,
            contextWindowTokens: 200_000,
            usedPercent: 60,
            compaction: nil
        )
        let profile = RemoteHostProfile(
            id: "h1",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317"))
        )
        let panel = ContextUsageDetailPanel(
            scope: ComposerUsageScope(profile: profile, sessionID: "s1"),
            usage: usage,
            isStale: true
        )
        let sheet = NaraSheet(title: "대화 문맥", onClose: {}) { panel }
            .frame(width: 320, height: 320)
        let sheetHost = NSHostingView(rootView: sheet)
        XCTAssertEqual(sheetHost.fittingSize.width, 320, accuracy: 1.0)
        XCTAssertEqual(sheetHost.fittingSize.height, 320, accuracy: 1.0)
        #endif
    }
}
