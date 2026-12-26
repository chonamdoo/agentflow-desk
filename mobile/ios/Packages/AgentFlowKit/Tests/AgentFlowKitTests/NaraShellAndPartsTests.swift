import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowFeatures

final class NaraShellAndPartsTests: XCTestCase {
    @MainActor
    func testPairingPresentationRejectsOpeningWhenAnotherSheetOwnsSingleSlot() {
        let router = AppRouter()
        XCTAssertTrue(router.sheetCoordinator.presentSheet(id: "drawer-recent"))
        router.isPairingPresented = true
        XCTAssertFalse(router.isPairingPresented)
        XCTAssertEqual(router.sheetCoordinator.rejectedNestedSheetCount, 1)
        XCTAssertEqual(router.sheetCoordinator.activeSheetId, "drawer-recent")

        router.sheetCoordinator.dismissSheet(id: "drawer-recent")
        router.isPairingPresented = true
        XCTAssertTrue(router.isPairingPresented)
        XCTAssertEqual(router.sheetCoordinator.activeSheetId, "pairing")

        let alert = NaraAlertModel(
            id: "confirm-stop",
            title: NaraCopy.stopAllConfirmTitle,
            message: NaraCopy.stopAllConfirmDetail,
            primaryLabel: NaraCopy.stopAllAction,
            secondaryLabel: NaraCopy.cancelFallback,
            isDestructive: true
        )
        XCTAssertTrue(router.sheetCoordinator.presentAlert(alert))
        XCTAssertFalse(router.sheetCoordinator.presentAlert(alert))

        router.isPairingPresented = false
        XCTAssertNil(router.sheetCoordinator.activeSheetId)
        XCTAssertNil(router.sheetCoordinator.activeAlert)
    }

    func testPhoneLockMatchesExactRulesIncludingFullPartialAndSectionEntries() {
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "conn_im", actionLabel: "any"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "conn_sl", actionLabel: "any"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "conn_w", actionLabel: "any"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "acct1", actionLabel: "API 키"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "chan", actionLabel: "Slack", section: "켜기"))
        XCTAssertFalse(NaraPhoneLock.isLocked(screen: "chan", actionLabel: "Slack", section: "알림"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "pjset", actionLabel: "모델", section: "AI마다 쓸 계정"))
        XCTAssertTrue(NaraPhoneLock.isLocked(screen: "safe", actionLabel: "새 대화"))
        XCTAssertFalse(NaraPhoneLock.isLocked(screen: "chat", actionLabel: "unknown-provider-xyz"))
    }

    @MainActor
    func testStartupRestoreSurvivesDelayedEmptyLoadAndSortsByUpdatedAtExcludingArchivedAt() {
        let suiteName = "nara.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let oldTime = Date(timeIntervalSince1970: 1_700_000_000)
        let midTime = Date(timeIntervalSince1970: 1_700_010_000)
        let newTime = Date(timeIntervalSince1970: 1_700_020_000)
        let p1Old = ProjectSessionSummary(id: "s1", projectId: "p1", title: "오래됨", status: "idle", updatedAt: oldTime)
        let p1ArchivedAt = ProjectSessionSummary(
            id: "s2", projectId: "p1", title: "보관됨", status: "idle",
            updatedAt: newTime, archivedAt: "2026-12-20T00:00:00Z"
        )
        let p1Latest = ProjectSessionSummary(id: "s3", projectId: "p1", title: "최신", status: "done", updatedAt: midTime)
        let p2Latest = ProjectSessionSummary(id: "s4", projectId: "p2", title: "타 프로젝트 최신", status: "idle", updatedAt: newTime)
        let projects = [
            ProjectSummary(id: "p1", name: "Alpha", path: "/a", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [p1Old, p1ArchivedAt, p1Latest]),
            ProjectSummary(id: "p2", name: "Beta", path: "/b", activeSessions: 0, needsYouCount: 0, cardState: .idle, sessions: [p2Latest])
        ]

        let router = AppRouter(lastSessionDefaults: defaults)
        router.activeHostId = "host-a"
        XCTAssertFalse(router.openLastProjectSessionIfNeeded(hostId: "host-a", projects: []))

        router.recordLastProjectSession(hostId: "host-a", projectId: "p1", sessionId: "s2")
        XCTAssertTrue(router.markHostProjectsLoaded(hostId: "host-a", projects: projects))
        XCTAssertEqual(
            router.homePath.last,
            .projectSession(projectId: "p1", sessionId: "s3", projectName: "Alpha", initialTitle: "최신")
        )

        router.selectedTab = .confirmations
        router.push(.settings)
        router.leavePreviousComputer()
        router.activeHostId = "host-b"
        router.resetStartupRestore(for: "host-b")
        XCTAssertFalse(router.markHostProjectsLoaded(hostId: "host-b", projects: projects))
        XCTAssertEqual(router.startupRestoreState(for: "host-b"), .pending)
        router.selectedTab = .home
        XCTAssertTrue(router.openLastProjectSessionIfNeeded(hostId: "host-b", projects: projects))
        XCTAssertEqual(
            router.homePath.last,
            .projectSession(projectId: "p2", sessionId: "s4", projectName: "Beta", initialTitle: "타 프로젝트 최신")
        )

        router.push(.projectSession(projectId: "p1", sessionId: "s1", projectName: "Alpha", initialTitle: "오래됨"))
        XCTAssertEqual(router.lastProjectSession(hostId: "host-b")?.projectId, "p1")
        XCTAssertEqual(router.lastProjectSession(hostId: "host-b")?.sessionId, "s1")
    }

    @MainActor
    func testComposerStopSwitchesToSendWhenDraftOrAttachmentExists() {
        XCTAssertTrue(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "   ",
                attachments: [],
                hasStopHandler: true
            )
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "추가 지시",
                attachments: [],
                hasStopHandler: true
            )
        )
        let attachment = ChatAttachmentDraft(
            id: "a1",
            name: "note.txt",
            mimeType: "text/plain",
            dataBase64: "YQ==",
            sizeBytes: 1
        )
        XCTAssertFalse(
            UnifiedChatComposer.showsStopButton(
                isRunning: true,
                text: "",
                attachments: [attachment],
                hasStopHandler: true
            )
        )
        XCTAssertTrue(
            UnifiedChatComposer.showsStoppingIndicator(
                isStopping: true,
                text: "",
                attachments: []
            )
        )
    }

    @MainActor
    func testDirectoryScopeInstanceFillDoesNotClearRestoredRouteAndNaraNumHandlesEmptyString() {
        let profile = RemoteHostProfile(id: "h1", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!)
        let before = DirectoryScope(ConnectionState(profiles: [profile], activeProfileId: profile.id))
        let afterState = ConnectionState(
            profiles: [profile],
            activeProfileId: profile.id,
            health: ServerHealth(ok: true, name: "af-desk", version: "1.0.0", uptimeSec: 1, instanceId: "inst-1")
        )
        let after = DirectoryScope(afterState)
        XCTAssertTrue(DirectoryScope.isInitialInstanceFill(from: before, to: after))
        XCTAssertFalse(DirectoryScope.isInitialInstanceFill(from: after, to: before))

        XCTAssertEqual(NaraNum.displayText(value: "", failed: false), NaraCopy.noValue)
        XCTAssertEqual(NaraNum.displayText(value: nil, failed: true), NaraCopy.loadFailed)
        XCTAssertEqual(NaraNum.displayText(value: "42", failed: false), "42")
    }

    @MainActor
    func testDrawerSheetUnmountOnDeepLinkDoesNotPermanentlyLockPairingSheet() {
        let router = AppRouter()
        XCTAssertTrue(router.sheetCoordinator.presentSheet(id: "drawer-search"))
        router.openQaAnchor(QaResumeAnchor(afRun: "run-1", requestId: "req-1", platform: .ios, attempt: 1))
        XCTAssertNil(router.sheetCoordinator.activeSheetId)
        router.isPairingPresented = true
        XCTAssertTrue(router.isPairingPresented)
        XCTAssertEqual(router.sheetCoordinator.activeSheetId, "pairing")
    }

    @MainActor
    func testColdStartDeepLinkBackEmptyHostAndManualAttachNeverHijackHome() {
        let suiteName = "nara.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let session = ProjectSessionSummary(
            id: "s-deep", projectId: "p1", title: "딥링크 대화", status: "idle",
            updatedAt: Date(timeIntervalSince1970: 1_700_020_000)
        )
        let project = ProjectSummary(
            id: "p1", name: "Alpha", path: "/a", activeSessions: 1, needsYouCount: 0,
            cardState: .idle, sessions: [session]
        )
        let profile = RemoteHostProfile(
            id: "host-cold", label: "Desk", baseURL: URL(string: "http://127.0.0.1:4317")!
        )
        var connection = ConnectionState(profiles: [profile], activeProfileId: profile.id)
        connection.hasLoadedProfiles = true

        let deepRouter = AppRouter(lastSessionDefaults: defaults)
        deepRouter.handleDeepLink(URL(string: "agentflow://session?sessionId=s-deep&projectName=Alpha")!)
        deepRouter.openPendingAppLink(connection: connection, bots: [], projects: [project])
        XCTAssertEqual(deepRouter.lastProjectSession(hostId: "host-cold")?.projectId, "p1")
        XCTAssertEqual(deepRouter.lastProjectSession(hostId: "host-cold")?.sessionId, "s-deep")
        deepRouter.pop()
        XCTAssertTrue(deepRouter.homePath.isEmpty)
        XCTAssertFalse(deepRouter.openLastProjectSessionIfNeeded(hostId: "host-cold", projects: [project]))
        XCTAssertTrue(deepRouter.homePath.isEmpty)

        let emptyRouter = AppRouter(lastSessionDefaults: defaults)
        emptyRouter.activeHostId = "host-empty"
        XCTAssertFalse(emptyRouter.openLastProjectSessionIfNeeded(hostId: "host-empty", projects: [], didFinishInitialLoad: true))
        XCTAssertFalse(emptyRouter.openLastProjectSessionIfNeeded(hostId: "host-empty", projects: [project], didFinishInitialLoad: true))
        XCTAssertTrue(emptyRouter.homePath.isEmpty)

        let manualRouter = AppRouter(lastSessionDefaults: defaults)
        manualRouter.activeHostId = "host-manual"
        manualRouter.markStartupRestoreHandled(for: "host-manual")
        XCTAssertFalse(manualRouter.openLastProjectSessionIfNeeded(hostId: "host-manual", projects: [project]))
        XCTAssertTrue(manualRouter.homePath.isEmpty)
    }
}
