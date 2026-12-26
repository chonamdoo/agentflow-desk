@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import XCTest
#if os(macOS)
import AppKit
import SwiftUI
#endif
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

    @MainActor
    func testRejectedDeepLinkDoesNotStickPendingAndOtherProjectSessionClearsPendingColdStart() {
        let suiteName = "nara.tests.\(UUID().uuidString)"
        let defaults = UserDefaults(suiteName: suiteName)!
        defer { defaults.removePersistentDomain(forName: suiteName) }

        let session = ProjectSessionSummary(
            id: "s-1", projectId: "p1", title: "최근 대화", status: "idle",
            updatedAt: Date(timeIntervalSince1970: 1_700_020_000)
        )
        let project = ProjectSummary(
            id: "p1", name: "Alpha", path: "/a", activeSessions: 1, needsYouCount: 0,
            cardState: .idle, sessions: [session]
        )
        let profile = RemoteHostProfile(
            id: "host-a", label: "Host A", baseURL: URL(string: "http://127.0.0.1:4317")!
        )
        var connection = ConnectionState(profiles: [profile], activeProfileId: profile.id)
        connection.hasLoadedProfiles = true

        let rejectedRouter = AppRouter(lastSessionDefaults: defaults)
        rejectedRouter.activeHostId = profile.id
        XCTAssertFalse(rejectedRouter.markHostProjectsLoaded(hostId: profile.id, projects: []))
        rejectedRouter.resetStartupRestore(for: profile.id)
        rejectedRouter.handleDeepLink(URL(string: "agentflow://session?sessionId=s-other&hostId=other-host")!)
        rejectedRouter.openPendingAppLink(connection: connection, bots: [], projects: [project])
        XCTAssertNotNil(rejectedRouter.linkNotice)
        XCTAssertNil(rejectedRouter.pendingAppLink)
        XCTAssertEqual(rejectedRouter.startupRestoreState(for: profile.id), .completed)
        XCTAssertTrue(rejectedRouter.homePath.isEmpty)
        XCTAssertFalse(rejectedRouter.markHostProjectsLoaded(hostId: profile.id, projects: [project]))
        XCTAssertTrue(rejectedRouter.homePath.isEmpty)

        let immediateRouter = AppRouter(lastSessionDefaults: defaults)
        immediateRouter.activeHostId = profile.id
        immediateRouter.handleDeepLink(URL(string: "agentflow://session?sessionId=s-other&hostId=other-host")!)
        _ = immediateRouter.markHostProjectsLoaded(hostId: profile.id, projects: [project])
        XCTAssertEqual(immediateRouter.startupRestoreState(for: profile.id), .pending)
        immediateRouter.openPendingAppLink(connection: connection, bots: [], projects: [project])
        XCTAssertEqual(immediateRouter.startupRestoreState(for: profile.id), .completed)
        XCTAssertTrue(immediateRouter.homePath.isEmpty)

        let switchRouter = AppRouter(lastSessionDefaults: defaults)
        switchRouter.activeHostId = profile.id
        switchRouter.push(.projectSession(projectId: "", sessionId: "s-cold", projectName: "", initialTitle: "콜드"))
        switchRouter.push(.projectSession(projectId: "p1", sessionId: "s-other-id", projectName: "Alpha", initialTitle: "다른 대화"))
        let coldSession = ProjectSessionSummary(id: "s-cold", projectId: "p1", title: "콜드", status: "idle")
        let projectWithBoth = ProjectSummary(
            id: "p1", name: "Alpha", path: "/a", activeSessions: 2, needsYouCount: 0,
            cardState: .idle, sessions: [session, coldSession]
        )
        _ = switchRouter.markHostProjectsLoaded(hostId: profile.id, projects: [projectWithBoth])
        XCTAssertEqual(switchRouter.lastProjectSession(hostId: profile.id)?.sessionId, "s-other-id")
    }

    func testQueuedMessageReducerFlowAndUnavailableSessionPreservesDraftAndHistory() {
        let reducer = ProjectSessionReducer()
        let session = ProjectSessionSummary(id: "s1", projectId: "p1", title: "배포 대화", status: "running")
        let existingMsg = ProjectSessionMessage(id: "m1", role: .assistant, content: "진행 중")
        let q1 = QueuedSessionMessage(id: "q1", sessionId: "s1", text: "먼저 봐 줘")
        let q2 = QueuedSessionMessage(id: "q2", sessionId: "s1", text: "끝나면 알려 줘")

        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s1", projectName: "Alpha", cachedSession: session)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(
                ProjectSessionDetail(session: session, messages: [existingMsg], queuedMessages: [q1, q2]),
                generation: state.loadGeneration
            )
        ).state
        XCTAssertEqual(state.queuedMessages.map(\.id), ["q1", "q2"])

        let held = reducer.reduce(state: state, intent: .holdQueuedMessage(messageId: "q2"))
        XCTAssertTrue(held.effects.isEmpty)
        XCTAssertTrue(held.state.heldQueuedMessageIds.contains("q2"))

        state = reducer.reduce(state: held.state, intent: .updateComposer("초안")).state
        let cancelStart = reducer.reduce(state: state, intent: .cancelQueuedMessage(messageId: "q1"))
        XCTAssertEqual(cancelStart.effects, [.deleteQueuedMessage(sessionId: "s1", messageId: "q1", restoredText: "먼저 봐 줘", attachmentCount: 0)])
        let cancelled = reducer.reduce(
            state: cancelStart.state,
            intent: .queuedMessageCancelled(sessionId: "s1", messageId: "q1", restoredText: "먼저 봐 줘", attachmentCount: 0, remaining: [q2])
        )
        XCTAssertEqual(cancelled.state.queuedMessages.map(\.id), ["q2"])
        XCTAssertEqual(cancelled.state.composerText, "초안\n먼저 봐 줘")

        let textAndAttachCancel = reducer.reduce(
            state: cancelled.state,
            intent: .queuedMessageCancelled(sessionId: "s1", messageId: "q-att", restoredText: "메모", attachmentCount: 2, remaining: [q2])
        )
        XCTAssertEqual(textAndAttachCancel.state.queueNotice, "글만 입력창에 돌려놨어요. 첨부파일 2개는 다시 붙여 주세요.")

        let attachOnlyCancel = reducer.reduce(
            state: textAndAttachCancel.state,
            intent: .queuedMessageCancelled(sessionId: "s1", messageId: "q-att2", restoredText: "", attachmentCount: 1, remaining: [q2])
        )
        XCTAssertEqual(attachOnlyCancel.state.queueNotice, "기다리던 말을 취소했어요. 첨부파일 1개는 입력창에 복원되지 않아요.")

        let afInfoItem = NotificationItem(
            id: "af:p1:card-9:info",
            title: "자동 알림",
            kind: .info,
            isError: false,
            createdAt: nil,
            rawKind: "info"
        )
        XCTAssertTrue(afInfoItem.isProtectedForSift)

        let turnQueueItem = QueuedSessionMessage(id: "turn-t1", sessionId: "s1", text: "턴 대기")
        let turnState = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "s1", projectName: "Alpha", cachedSession: session)
        ).state
        let turnLoaded = reducer.reduce(
            state: turnState,
            intent: .loaded(ProjectSessionDetail(session: session, queuedMessages: [turnQueueItem]), generation: turnState.loadGeneration)
        ).state
        let turnSendNow = reducer.reduce(state: turnLoaded, intent: .sendQueuedMessageNow(messageId: "turn-t1"))
        XCTAssertEqual(turnSendNow.effects, [.postSendQueuedNow(sessionId: "s1", messageId: "turn-t1")])
        let turnCancel = reducer.reduce(state: turnLoaded, intent: .cancelQueuedMessage(messageId: "turn-t1"))
        XCTAssertEqual(turnCancel.effects, [.deleteQueuedMessage(sessionId: "s1", messageId: "turn-t1", restoredText: "턴 대기", attachmentCount: 0)])

        let sendNowStart = reducer.reduce(state: cancelled.state, intent: .sendQueuedMessageNow(messageId: "q2"))
        XCTAssertEqual(sendNowStart.effects, [.postSendQueuedNow(sessionId: "s1", messageId: "q2")])
        let alreadySent = reducer.reduce(
            state: sendNowStart.state,
            intent: .queuedMessageActionFailed(sessionId: "s1", messageId: "q2", code: "already_sent", message: "conflict")
        )
        XCTAssertTrue(alreadySent.state.queuedMessages.isEmpty)
        XCTAssertEqual(alreadySent.state.queueNotice, "이미 보냈거나 지워진 말이에요.")

        let ownerOnly = reducer.reduce(
            state: sendNowStart.state,
            intent: .queuedMessageActionFailed(sessionId: "s1", messageId: "q2", code: "owner_required", message: "forbidden")
        )
        XCTAssertEqual(ownerOnly.state.queuedMessages.map(\.id), ["q2"])
        XCTAssertEqual(ownerOnly.state.queueNotice, "이 말은 컴퓨터에서만 바꾸거나 지울 수 있어요.")

        let unavailable = reducer.reduce(
            state: alreadySent.state,
            intent: .loadUnavailable(statusCode: 404, code: "session_not_found", message: "not found", generation: alreadySent.state.loadGeneration)
        ).state
        XCTAssertTrue(unavailable.accessState.isUnavailable)
        XCTAssertEqual(unavailable.messages, [existingMsg])
        XCTAssertEqual(unavailable.session?.title, "배포 대화")
        XCTAssertEqual(unavailable.composerText, "초안\n먼저 봐 줘")
        let blockedSend = reducer.reduce(state: unavailable, intent: .sendMessage)
        XCTAssertTrue(blockedSend.effects.isEmpty)

        XCTAssertEqual(SessionAccessDeniedError.classify(statusCode: 403, code: "project_forbidden"), .unavailable(statusCode: 403, code: "project_forbidden"))
        XCTAssertEqual(SessionAccessDeniedError.classify(statusCode: 404, code: nil), .unavailable(statusCode: 404, code: nil))
        XCTAssertNil(SessionAccessDeniedError.classify(statusCode: 403, code: "mobile_readonly"))
        XCTAssertNil(SessionAccessDeniedError.classify(statusCode: 403, code: "token_revoked"))

        XCTAssertEqual(UserFacingCopy.sessionAutonomyLabelKo("read_only"), "읽기 전용")
        XCTAssertEqual(UserFacingCopy.sessionAutonomyLabelKo("supervised"), "승인 후 실행")
        XCTAssertEqual(UserFacingCopy.sessionAutonomyLabelKo("auto"), "자동")
        XCTAssertEqual(UserFacingCopy.sessionAutonomyLabelKo("full"), "전체 허용")
    }

    func testNotificationsReducerDismissRespectsSkippedAfIdsAndZeroUpdated() {
        let reducer = NotificationsReducer()
        let infoItem = NotificationItem(id: "inb-info-1", title: "안내", kind: .info, isError: false, createdAt: nil, rawKind: "info")
        let afItem = NotificationItem(id: "af:p1:card-1:attach_stalled", title: "워커 멈춤", kind: .needsYou, isError: false, createdAt: nil, rawKind: "attach_stalled")
        var state = reducer.reduce(state: NotificationsState(), intent: .loaded([infoItem, afItem])).state
        let initialRev = state.snapshotRevision
        XCTAssertGreaterThan(initialRev, 0)

        let skipStart = reducer.reduce(state: state, intent: .dismiss(afItem.id))
        XCTAssertEqual(skipStart.effects, [.dismissNotification(id: afItem.id)])
        let skipped = reducer.reduce(
            state: skipStart.state,
            intent: .dismissed(id: afItem.id, result: InboxDismissResult(updated: 0, skippedAfIds: [afItem.id]))
        )
        XCTAssertTrue(skipped.state.items.contains(afItem))
        XCTAssertEqual(skipped.state.dismissNotice, "치울 수 없는 항목이에요.")
        XCTAssertTrue(skipped.state.dismissingIds.isEmpty)

        let zeroStart = reducer.reduce(state: skipped.state, intent: .dismiss(infoItem.id))
        let zeroResult = reducer.reduce(
            state: zeroStart.state,
            intent: .dismissed(id: infoItem.id, result: InboxDismissResult(updated: 0, skippedAfIds: []))
        )
        XCTAssertTrue(zeroResult.state.items.contains(infoItem))
        XCTAssertEqual(zeroResult.state.dismissNotice, "이미 처리됐거나 치울 수 없는 항목이에요.")

        let okStart = reducer.reduce(state: zeroResult.state, intent: .dismiss(infoItem.id))
        let okResult = reducer.reduce(
            state: okStart.state,
            intent: .dismissed(id: infoItem.id, result: InboxDismissResult(updated: 1, skippedAfIds: []))
        )
        XCTAssertFalse(okResult.state.items.contains(infoItem))
        XCTAssertNil(okResult.state.dismissNotice)

        let failedStart = reducer.reduce(state: okResult.state, intent: .dismiss(afItem.id))
        let failedResult = reducer.reduce(
            state: failedStart.state,
            intent: .dismissFailed(id: afItem.id, message: "치우기 실패")
        )
        XCTAssertTrue(failedResult.state.items.contains(afItem))
        XCTAssertEqual(failedResult.state.dismissNotice, "치우기 실패")

        state = reducer.reduce(state: failedResult.state, intent: .loaded([afItem])).state
        XCTAssertGreaterThan(state.snapshotRevision, initialRev)
    }

    @MainActor
    func testSheetCoordinatorReleasesTrackedSheetIdOnDismissEvenAfterStateCleared() {
        let coordinator = NaraSheetCoordinator()
        let trackedId = "approval-deny-apr-1"
        XCTAssertTrue(coordinator.presentSheet(id: trackedId))
        XCTAssertEqual(coordinator.activeSheetId, trackedId)
        coordinator.dismissSheet(id: trackedId)
        XCTAssertNil(coordinator.activeSheetId)
        XCTAssertTrue(coordinator.presentSheet(id: "session-recall-search"))
        coordinator.dismissSheet(id: "session-recall-search")
        XCTAssertNil(coordinator.activeSheetId)

        let mapped = DtoMapper.mapQueuedMessage(
            QueuedMessageDTO(
                id: "q-att",
                sessionId: "s1",
                input: .object([
                    "text": .string("파일 확인해 줘"),
                    "attachments": .array([.object(["name": .string("a.png")]), .object(["name": .string("b.pdf")])])
                ]),
                sender: "user",
                createdAt: nil,
                editable: true
            ),
            fallbackSessionId: "s1"
        )
        XCTAssertEqual(mapped.text, "파일 확인해 줘")
        XCTAssertEqual(mapped.attachmentCount, 2)
    }

    @MainActor
    func testDiffDetailPreservesWideHorizontalWidthInUnifiedAndSplitModes() {
        #if os(macOS)
        let longText = "let veryLongIdentifier = computeSomethingWithManyParametersAndDetailedDiagnostics(first: alphaValue, second: betaValue, third: gammaValue, fourth: deltaValue, fifth: epsilonValue)"
        let lines = [
            DiffHunkLine(id: "l1", oldLine: 10, newLine: 10, kind: .context, text: "func runExample() {"),
            DiffHunkLine(id: "l2", oldLine: 11, newLine: nil, kind: .deletion, text: "    return oldShortValue()"),
            DiffHunkLine(id: "l3", oldLine: nil, newLine: 11, kind: .addition, text: "    " + longText),
            DiffHunkLine(id: "l4", oldLine: 12, newLine: 12, kind: .context, text: "}")
        ]
        let file = DiffFile(path: "Sources/Example/VeryWideDiffFile.swift", additions: 1, deletions: 1, lines: lines)
        let run = RunEvidence(
            runId: "run-1",
            projectId: "proj-1",
            title: "Diff 폭 검증",
            cardState: .needsYou,
            diffFiles: [file],
            visualItems: [],
            pullRequest: nil,
            actions: []
        )
        let card = BoardCard(
            id: "card-1",
            title: "Diff 폭 검증",
            cardState: .needsYou,
            waitingKind: .human,
            origin: .afRun(project: "proj-1", run: "run-1"),
            characterSeed: "diff"
        )
        let setter = NSSelectorFromString("accessibilitySetValue:forAttribute:")
        if NSApplication.shared.responds(to: setter) {
            NSApplication.shared.perform(setter, with: NSNumber(value: true), with: "AXEnhancedUserInterface" as NSString)
        }
        defer {
            if NSApplication.shared.responds(to: setter) {
                NSApplication.shared.perform(setter, with: NSNumber(value: false), with: "AXEnhancedUserInterface" as NSString)
            }
        }
        for layout in [DiffLayout.unified, DiffLayout.split] {
            let state = EvidenceState(card: card, evidence: run, layout: layout, isLoading: false)
            let store = EvidenceStore(initialState: state, reducer: EvidenceReducer()) { effect, send in
                if case .fetchEvidence(_, _, _, _, let generation, _) = effect {
                    send(.loaded(run, generation: generation))
                }
            }
            let host = NSHostingView(rootView: AnyView(
                EvidenceDetailView(
                    evidence: store,
                    card: card,
                    authenticate: { true },
                    loadImage: { _ in Data() }
                )
                .environment(\.colorScheme, .light)
            ))
            let win = NSWindow(
                contentRect: NSRect(x: 0, y: 0, width: 375, height: 600),
                styleMask: [.titled],
                backing: .buffered,
                defer: false
            )
            win.isReleasedWhenClosed = false
            win.contentView = host
            win.orderFrontRegardless()
            host.frame = NSRect(x: 0, y: 0, width: 375, height: 600)
            host.layoutSubtreeIfNeeded()
            RunLoop.main.run(until: Date().addingTimeInterval(0.25))
            host.layoutSubtreeIfNeeded()
            var found: [NSAccessibilityElementProtocol] = []
            var queue: [Any] = [win]
            while !queue.isEmpty {
                let next = queue.removeFirst()
                if let el = next as? NSAccessibilityElementProtocol { found.append(el) }
                queue += (next as AnyObject).accessibilityChildren?() ?? []
            }
            let lineWidth = found.compactMap { el -> CGFloat? in
                let obj = el as AnyObject
                let val = (obj.responds(to: NSSelectorFromString("accessibilityValue")) ? obj.value(forKey: "accessibilityValue") as? String : nil) ?? ""
                let lbl = (obj.responds(to: NSSelectorFromString("accessibilityLabel")) ? obj.value(forKey: "accessibilityLabel") as? String : nil) ?? ""
                guard val.contains("veryLongIdentifier") || lbl.contains("veryLongIdentifier") else { return nil }
                return obj.accessibilityFrame?().width
            }.max() ?? 0
            XCTAssertGreaterThan(lineWidth, 300, "layout=\(layout)")
            win.close()
        }
        #endif
    }
}
