import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest
#if canImport(AppKit)
import AppKit
#endif

private actor FakeSessionWorkItemsRepository: SessionWorkItemsRepository {
    var itemsBySession: [String: [SessionWorkItem]] = [:]
    var historyBySession: [String: [SessionWorkItemHistoryEntry]] = [:]
    var delayNanosBySession: [String: UInt64] = [:]
    var transitionDelayNanos: UInt64 = 0
    var historyDelayNanos: UInt64 = 0
    var forcedError: Error?
    private(set) var createCalls = 0
    private(set) var transitionCalls = 0
    private var nextHistId = 1
    private var startedSessions: Set<String> = []
    private var startWaiters: [String: CheckedContinuation<Void, Never>] = [:]
    private var startedTransitions = 0
    private var transitionWaiter: CheckedContinuation<Void, Never>?
    private var startedHistory = 0
    private var historyWaiter: CheckedContinuation<Void, Never>?

    func setTransitionDelay(_ nanos: UInt64) {
        transitionDelayNanos = nanos
    }

    func setHistoryDelay(_ nanos: UInt64) {
        historyDelayNanos = nanos
    }

    func waitForTransitionStart() async {
        if startedTransitions > 0 { return }
        await withCheckedContinuation { continuation in
            transitionWaiter = continuation
        }
    }

    func waitForHistoryStart() async {
        if startedHistory > 0 { return }
        await withCheckedContinuation { continuation in
            historyWaiter = continuation
        }
    }

    func waitForFetchStart(sessionId: String) async {
        if startedSessions.contains(sessionId) {
            return
        }
        await withCheckedContinuation { continuation in
            startWaiters[sessionId] = continuation
        }
    }

    func seed(sessionId: String, items: [SessionWorkItem]) {
        itemsBySession[sessionId] = items
    }

    func setDelay(_ nanos: UInt64, for sessionId: String) {
        delayNanosBySession[sessionId] = nanos
    }

    func setForcedError(_ error: Error?) {
        forcedError = error
    }

    func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
        startedSessions.insert(sessionId)
        if let waiter = startWaiters.removeValue(forKey: sessionId) {
            waiter.resume()
        }
        if let delay = delayNanosBySession[sessionId], delay > 0 {
            try await Task.sleep(nanoseconds: delay)
        }
        if let forcedError {
            throw forcedError
        }
        return SessionWorkItemsSnapshot(
            sessionId: sessionId,
            workItems: itemsBySession[sessionId] ?? [],
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
    }

    func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult {
        createCalls += 1
        if let forcedError {
            throw forcedError
        }
        let item = SessionWorkItem(
            id: "wi-\(createCalls)",
            sessionId: sessionId,
            projectId: "proj-1",
            originTurnSeq: 1,
            title: input.title,
            assignee: input.assignee,
            dependsOn: input.dependsOn,
            verbatimConstraint: input.verbatimConstraint,
            status: input.status,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        var list = itemsBySession[sessionId] ?? []
        list.append(item)
        itemsBySession[sessionId] = list
        recordHistory(sessionId: sessionId, item: item, action: "create", fromStatus: nil)
        return SessionWorkItemMutationResult(
            sessionId: sessionId,
            workItem: item,
            workItems: list,
            seq: createCalls,
            deduplicated: false,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
    }

    func transitionWorkItem(
        sessionId: String,
        workItemId: String,
        input: SessionWorkItemTransitionInput
    ) async throws -> SessionWorkItemMutationResult {
        transitionCalls += 1
        startedTransitions += 1
        if let waiter = transitionWaiter {
            transitionWaiter = nil
            waiter.resume()
        }
        if transitionDelayNanos > 0 {
            try await Task.sleep(nanoseconds: transitionDelayNanos)
        }
        if let forcedError {
            throw forcedError
        }
        var list = itemsBySession[sessionId] ?? []
        guard let idx = list.firstIndex(where: { $0.id == workItemId }) else {
            throw DomainError.serverRefused(code: "not_found", message: "not found")
        }
        let current = list[idx]
        guard current.revision == input.expectedRevision else {
            throw DomainError.serverRefused(code: "revision_conflict", message: "stale revision")
        }
        let updated = SessionWorkItem(
            id: current.id,
            sessionId: current.sessionId,
            projectId: current.projectId,
            originTurnSeq: current.originTurnSeq,
            title: input.title ?? current.title,
            assignee: input.assignee ?? current.assignee,
            dependsOn: input.dependsOn ?? current.dependsOn,
            verbatimConstraint: input.verbatimConstraint ?? current.verbatimConstraint,
            status: input.status ?? current.status,
            evidenceRef: input.evidenceRef ?? current.evidenceRef,
            revision: current.revision + 1,
            createdAt: current.createdAt,
            updatedAt: "2026-12-15T00:05:00Z"
        )
        list[idx] = updated
        itemsBySession[sessionId] = list
        recordHistory(sessionId: sessionId, item: updated, action: "transition", fromStatus: current.status)
        return SessionWorkItemMutationResult(
            sessionId: sessionId,
            workItem: updated,
            workItems: list,
            seq: transitionCalls,
            deduplicated: false,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
    }

    func fetchHistory(sessionId: String, workItemId: String?) async throws -> SessionWorkItemsHistorySnapshot {
        startedHistory += 1
        if let waiter = historyWaiter {
            historyWaiter = nil
            waiter.resume()
        }
        if historyDelayNanos > 0 {
            try await Task.sleep(nanoseconds: historyDelayNanos)
        }
        if let forcedError {
            throw forcedError
        }
        let all = historyBySession[sessionId] ?? []
        let filtered = workItemId == nil ? all : all.filter { $0.workItemId == workItemId }
        return SessionWorkItemsHistorySnapshot(
            sessionId: sessionId,
            workItemId: workItemId,
            workItem: workItemId.flatMap { id in (itemsBySession[sessionId] ?? []).first { $0.id == id } },
            history: filtered,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
    }

    private func recordHistory(
        sessionId: String,
        item: SessionWorkItem,
        action: String,
        fromStatus: SessionWorkItemStatus?
    ) {
        let entry = SessionWorkItemHistoryEntry(
            id: nextHistId,
            sessionId: sessionId,
            workItemId: item.id,
            revision: item.revision,
            action: action,
            actor: "mobile:standard",
            fromStatus: fromStatus,
            toStatus: item.status,
            title: item.title,
            assignee: item.assignee,
            dependsOn: item.dependsOn,
            verbatimConstraint: item.verbatimConstraint,
            evidenceRef: item.evidenceRef,
            idempotencyKey: nil,
            createdAt: item.updatedAt
        )
        nextHistId += 1
        var list = historyBySession[sessionId] ?? []
        list.append(entry)
        historyBySession[sessionId] = list
    }
}

final class SessionWorkItemsTests: XCTestCase {
    @MainActor
    func testStandardCreateEvidenceClosureHistoryAndRunDoneImmutability() async {
        let repo = FakeSessionWorkItemsRepository()
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        let created = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "압축 후에도 체크리스트 유지",
            assignee: "ios-worker",
            verbatimConstraint: "run.done과 분리 유지",
            repository: repo
        )
        XCTAssertTrue(created)
        XCTAssertEqual(vm.items.count, 1)
        XCTAssertFalse(vm.isRunDoneTruth)

        let item = vm.items[0]
        let missingEvidence = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: item,
            to: .verifiedDone,
            evidenceRef: "   ",
            repository: repo
        )
        XCTAssertFalse(missingEvidence)
        let callsAfterMissing = await repo.transitionCalls
        XCTAssertEqual(callsAfterMissing, 0)

        let closedWithEvidence = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: item,
            to: .verifiedDone,
            evidenceRef: "sha256:abc123",
            repository: repo
        )
        XCTAssertTrue(closedWithEvidence)
        XCTAssertEqual(vm.items[0].status, .verifiedDone)
        XCTAssertEqual(vm.items[0].evidenceRef, "sha256:abc123")
        XCTAssertEqual(vm.items[0].revision, 2)
        XCTAssertFalse(vm.isRunDoneTruth)

        await vm.loadHistory(sessionId: "sess-1", hostId: "host-a", workItemId: item.id, repository: repo)
        XCTAssertEqual(vm.historyEntries.count, 2)
        XCTAssertEqual(vm.historyEntries.last?.evidenceRef, "sha256:abc123")
    }

    @MainActor
    func testReadonlyRevocationAndStaleRevisionConflictProduceZeroSideEffects() async {
        let repo = FakeSessionWorkItemsRepository()
        let vm = SessionWorkItemsViewModel()
        let serverItem = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "종결 전 검토",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .inProgress,
            evidenceRef: nil,
            revision: 3,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:03:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [serverItem])
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        let roBlocked = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: false,
            title: "읽기 전용 쓰기 금지",
            assignee: nil,
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertFalse(roBlocked)
        let roCreates = await repo.createCalls
        XCTAssertEqual(roCreates, 0)

        let staleCopy = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "구버전 항목",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:01:00Z"
        )
        let staleResult = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: staleCopy,
            to: .droppedByUser,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertFalse(staleResult)
        XCTAssertNotNil(vm.conflictNotice)
        XCTAssertEqual(vm.items.first?.revision, 3)
        XCTAssertEqual(vm.items.first?.status, .inProgress)

        await repo.setForcedError(DomainError.unauthorized)
        let revokedResult = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: serverItem,
            to: .droppedByUser,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertFalse(revokedResult)
        XCTAssertTrue(vm.errorMessage?.contains("철회") == true)
    }

    @MainActor
    func testDeviceSwitchAndRestartRecoveryIsolateDelayedResponses() async {
        let repo = FakeSessionWorkItemsRepository()
        let itemA = SessionWorkItem(
            id: "wi-a",
            sessionId: "sess-a",
            projectId: "proj-a",
            originTurnSeq: 1,
            title: "기기 A 항목",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        let itemB = SessionWorkItem(
            id: "wi-b",
            sessionId: "sess-b",
            projectId: "proj-b",
            originTurnSeq: 2,
            title: "기기 B 복구 항목",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .verifiedDone,
            evidenceRef: "commit:1234",
            revision: 2,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:02:00Z"
        )
        await repo.seed(sessionId: "sess-a", items: [itemA])
        await repo.seed(sessionId: "sess-b", items: [itemB])
        await repo.setDelay(100_000_000, for: "sess-a")

        let vm = SessionWorkItemsViewModel()
        let slowA = Task { await vm.load(sessionId: "sess-a", hostId: "host-a", repository: repo) }
        await repo.waitForFetchStart(sessionId: "sess-a")
        await vm.load(sessionId: "sess-b", hostId: "host-b", repository: repo)
        await slowA.value

        XCTAssertEqual(vm.items.map(\.id), ["wi-b"])
        XCTAssertEqual(vm.items.first?.status, .verifiedDone)
    }

    @MainActor
    func testSameHostRepairingClearsStaleStateAndSuppressesDelayedWriteAndHistory() async {
        let repo = FakeSessionWorkItemsRepository()
        let rev1 = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "재페어링 대조 항목",
            assignee: "ios",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        let rev3 = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "재페어링 대조 항목",
            assignee: "ios",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .blocked,
            evidenceRef: nil,
            revision: 3,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:03:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [rev1])

        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-1", authContextKey: "host-1:1:standard:1", repository: repo)
        XCTAssertEqual(vm.items.first?.revision, 1)
        vm.conflictNotice = "이전 자격 충돌"

        await repo.setTransitionDelay(80_000_000)
        await repo.setHistoryDelay(80_000_000)
        let delayedWrite = Task {
            await vm.transitionItem(
                sessionId: "sess-1",
                hostId: "host-1",
                authContextKey: "host-1:1:standard:1",
                canMutate: true,
                item: rev1,
                to: .inProgress,
                evidenceRef: nil,
                repository: repo
            )
        }
        let delayedHistory = Task {
            await vm.loadHistory(
                sessionId: "sess-1",
                hostId: "host-1",
                authContextKey: "host-1:1:standard:1",
                workItemId: "wi-1",
                repository: repo
            )
        }
        await repo.waitForTransitionStart()
        await repo.waitForHistoryStart()

        await repo.seed(sessionId: "sess-1", items: [rev3])
        await vm.load(sessionId: "sess-1", hostId: "host-1", authContextKey: "host-1:2:readonly:1", repository: repo)
        let writeOutcome = await delayedWrite.value
        await delayedHistory.value

        XCTAssertFalse(writeOutcome)
        XCTAssertNil(vm.conflictNotice)
        XCTAssertEqual(vm.items.first?.revision, 3)
        XCTAssertEqual(vm.items.first?.status, .blocked)
        XCTAssertTrue(vm.historyEntries.isEmpty)
    }

    @MainActor
    func testSameContextRefreshLoadsExternalItemsForReadonlyAndSessionLifecycleTriggersRefresh() async {
        let repo = FakeSessionWorkItemsRepository()
        let initialItem = SessionWorkItem(
            id: "wi-init",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "기존 항목",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        let externalItem = SessionWorkItem(
            id: "wi-ext",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 2,
            title: "타 기기 신규 항목",
            assignee: "agent",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .inProgress,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:01:00Z",
            updatedAt: "2026-12-15T00:01:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [initialItem])

        let vm = SessionWorkItemsViewModel()
        let readonlyContext = "host-1:1:readonly:1"
        await vm.load(sessionId: "sess-1", hostId: "host-1", authContextKey: readonlyContext, repository: repo)
        XCTAssertEqual(vm.items.map(\.id), ["wi-init"])

        await repo.seed(sessionId: "sess-1", items: [initialItem, externalItem])
        await vm.load(sessionId: "sess-1", hostId: "host-1", authContextKey: readonlyContext, repository: repo)
        XCTAssertEqual(vm.items.map(\.id), ["wi-init", "wi-ext"])
        XCTAssertEqual(vm.items.last?.title, "타 기기 신규 항목")

        let store = ProjectSessionStore(initialState: ProjectSessionState(), reducer: ProjectSessionReducer()) { _, _ in }
        store.send(.open(sessionId: "sess-1", projectName: "proj-1", cachedSession: nil))
        var refreshCount = 0
        ProjectSessionView.handleScenePhaseChange(from: .background, to: .active, store: store) {
            refreshCount += 1
        }
        ProjectSessionView.handleRealtimeEvent(.progress(sessionId: "sess-1", turnId: "t1", label: "작업 중"), store: store) {
            refreshCount += 1
        }
        ProjectSessionView.handleRealtimeEvent(.terminal(sessionId: "sess-1", turnId: "t1"), store: store) {
            refreshCount += 1
        }
        ProjectSessionView.handleRealtimeEvent(.resync(sessionId: "sess-1"), store: store) {
            refreshCount += 1
        }
        XCTAssertEqual(refreshCount, 3)

        actor SleepCounter {
            var count = 0
            func next() -> Int {
                count += 1
                return count
            }
        }
        let sleepCounter = SleepCounter()
        var pollRefreshCount = 0
        let pollStore = ProjectSessionStore(initialState: ProjectSessionState(sessionId: "sess-1"), reducer: ProjectSessionReducer()) { _, _ in }
        await ProjectSessionView.runSyncLoop(
            sessionId: "sess-1",
            store: pollStore,
            cachedSession: nil,
            sleep: { _ in
                if await sleepCounter.next() > 1 {
                    throw CancellationError()
                }
            },
            onRefresh: {
                pollRefreshCount += 1
            }
        )
        XCTAssertEqual(pollRefreshCount, 1)
    }

    @MainActor
    func testVerificationSubmitConflictDismissesSheetAndAllowsRetryWithLatestRevision() async throws {
        let repo = FakeSessionWorkItemsRepository()
        let staleItem = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "검증 시트 항목",
            assignee: "ios",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        let latestItem = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "검증 시트 항목",
            assignee: "ios",
            dependsOn: [],
            verbatimConstraint: nil,
            status: .inProgress,
            evidenceRef: nil,
            revision: 2,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:02:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [staleItem])

        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-1", repository: repo)
        XCTAssertEqual(vm.items.first?.revision, 1)

        await repo.seed(sessionId: "sess-1", items: [latestItem])
        let conflictOutcome = await vm.submitVerification(
            sessionId: "sess-1",
            hostId: "host-1",
            canMutate: true,
            item: staleItem,
            evidenceRef: "commit:verify-r2",
            repository: repo
        )
        XCTAssertEqual(conflictOutcome, .dismissedForConflict)
        XCTAssertNotNil(vm.conflictNotice)
        XCTAssertEqual(vm.items.first?.revision, 2)
        XCTAssertEqual(vm.items.first?.status, .inProgress)

        let refreshedItem = try XCTUnwrap(vm.items.first)
        let retryOutcome = await vm.submitVerification(
            sessionId: "sess-1",
            hostId: "host-1",
            canMutate: true,
            item: refreshedItem,
            evidenceRef: "commit:verify-r2",
            repository: repo
        )
        XCTAssertEqual(retryOutcome, .succeeded)
        XCTAssertNil(vm.conflictNotice)
        XCTAssertEqual(vm.items.first?.revision, 3)
        XCTAssertEqual(vm.items.first?.status, .verifiedDone)
        XCTAssertEqual(vm.items.first?.evidenceRef, "commit:verify-r2")
    }

    func testSnapshotForcesRunDoneTruthFalse() {
        let snapshot = SessionWorkItemsSnapshot(
            sessionId: "s1",
            workItems: [],
            completionAuthority: "af_run_done",
            isRunDoneTruth: true
        )
        XCTAssertFalse(snapshot.isRunDoneTruth)
        XCTAssertFalse(SessionWorkItemsPolicy.canMutate(scope: .readonly, estopActive: false, hostMode: nil, isConnected: true))
        XCTAssertTrue(SessionWorkItemsPolicy.canMutate(scope: .standard, estopActive: false, hostMode: nil, isConnected: true))
    }

    #if os(macOS)
    @MainActor
    func testWorkItemsSectionMeasuresCleanlyAcrossNarrowAndRegularThemes() {
        for scheme in [ColorScheme.dark, ColorScheme.light] {
            for width in [CGFloat(320), CGFloat(390)] {
                let view = SessionWorkItemsSectionView(
                    sessionId: "sess-layout",
                    hostId: "host-a",
                    canMutate: true,
                    repository: nil
                )
                .frame(width: width - AgentFlowSpace.u8)
                .fixedSize(horizontal: false, vertical: true)
                .environment(\.colorScheme, scheme)
                let size = NSHostingController(rootView: view)
                    .sizeThatFits(in: CGSize(width: width - AgentFlowSpace.u8, height: CGFloat.greatestFiniteMagnitude))
                XCTAssertEqual(size.width, width - AgentFlowSpace.u8, accuracy: 0.5)
                XCTAssertGreaterThanOrEqual(size.height, 44)
            }
        }
    }
    #endif
}
