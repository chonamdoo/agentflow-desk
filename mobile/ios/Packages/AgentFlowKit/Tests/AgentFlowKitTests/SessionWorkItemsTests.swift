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
    var failNextCreateError: Error?
    var failNextTransitionError: Error?
    var commitBeforeThrowingCreate = false
    private(set) var fetchCalls = 0
    private(set) var createCalls = 0
    private(set) var transitionCalls = 0
    private(set) var createIdempotencyKeys: [String] = []
    private(set) var transitionIdempotencyKeys: [String] = []
    private var createReceipts: [String: (fingerprint: String, result: SessionWorkItemMutationResult)] = [:]
    private var transitionReceipts: [String: (fingerprint: String, result: SessionWorkItemMutationResult)] = [:]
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

    func setFailNextCreateError(_ error: Error?, commitBeforeThrowing: Bool = false) {
        failNextCreateError = error
        commitBeforeThrowingCreate = commitBeforeThrowing
    }

    func setFailNextTransitionError(_ error: Error?) {
        failNextTransitionError = error
    }

    func fetchWorkItems(sessionId: String) async throws -> SessionWorkItemsSnapshot {
        fetchCalls += 1
        let snapshotItems = itemsBySession[sessionId] ?? []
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
            workItems: snapshotItems,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
    }

    func createWorkItem(sessionId: String, input: SessionWorkItemCreateInput) async throws -> SessionWorkItemMutationResult {
        createCalls += 1
        createIdempotencyKeys.append(input.idempotencyKey)
        var pendingThrow: Error?
        if let nextError = failNextCreateError {
            failNextCreateError = nil
            if commitBeforeThrowingCreate {
                commitBeforeThrowingCreate = false
                pendingThrow = nextError
            } else {
                throw nextError
            }
        }
        if let forcedError {
            throw forcedError
        }
        let fingerprint = "\(sessionId)|\(input.title)|\(input.assignee ?? "")|\(input.verbatimConstraint ?? "")|\(input.status.rawValue)"
        if let cached = createReceipts[input.idempotencyKey] {
            if cached.fingerprint != fingerprint {
                throw DomainError.serverRefused(
                    code: "work_item_idempotency_conflict",
                    message: "idempotency key reused with different payload"
                )
            }
            return SessionWorkItemMutationResult(
                sessionId: cached.result.sessionId,
                workItem: cached.result.workItem,
                workItems: cached.result.workItems,
                seq: cached.result.seq,
                deduplicated: true,
                completionAuthority: cached.result.completionAuthority,
                isRunDoneTruth: false
            )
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
        let result = SessionWorkItemMutationResult(
            sessionId: sessionId,
            workItem: item,
            workItems: list,
            seq: createCalls,
            deduplicated: false,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
        createReceipts[input.idempotencyKey] = (fingerprint, result)
        if let pendingThrow {
            throw pendingThrow
        }
        return result
    }

    func transitionWorkItem(
        sessionId: String,
        workItemId: String,
        input: SessionWorkItemTransitionInput
    ) async throws -> SessionWorkItemMutationResult {
        transitionCalls += 1
        transitionIdempotencyKeys.append(input.idempotencyKey)
        startedTransitions += 1
        if let waiter = transitionWaiter {
            transitionWaiter = nil
            waiter.resume()
        }
        if transitionDelayNanos > 0 {
            try await Task.sleep(nanoseconds: transitionDelayNanos)
        }
        if let nextError = failNextTransitionError {
            failNextTransitionError = nil
            throw nextError
        }
        if let forcedError {
            throw forcedError
        }
        let fingerprint = "\(sessionId)|\(workItemId)|\(input.expectedRevision)|\(input.status?.rawValue ?? "")|\(input.evidenceRef ?? "")"
        if let cached = transitionReceipts[input.idempotencyKey] {
            if cached.fingerprint != fingerprint {
                throw DomainError.serverRefused(
                    code: "work_item_idempotency_conflict",
                    message: "idempotency key reused with different payload"
                )
            }
            return SessionWorkItemMutationResult(
                sessionId: cached.result.sessionId,
                workItem: cached.result.workItem,
                workItems: cached.result.workItems,
                seq: cached.result.seq,
                deduplicated: true,
                completionAuthority: cached.result.completionAuthority,
                isRunDoneTruth: false
            )
        }
        var list = itemsBySession[sessionId] ?? []
        guard let idx = list.firstIndex(where: { $0.id == workItemId }) else {
            throw DomainError.serverRefused(code: "not_found", message: "not found")
        }
        let current = list[idx]
        guard current.revision == input.expectedRevision else {
            throw DomainError.serverRefused(code: "revision_conflict", message: "stale revision")
        }
        let nextStatus = input.status ?? current.status
        let nextEvidence: String? = nextStatus == .verifiedDone
            ? (input.evidenceRef ?? current.evidenceRef)
            : nil
        let updated = SessionWorkItem(
            id: current.id,
            sessionId: current.sessionId,
            projectId: current.projectId,
            originTurnSeq: current.originTurnSeq,
            title: input.title ?? current.title,
            assignee: input.assignee ?? current.assignee,
            dependsOn: input.dependsOn ?? current.dependsOn,
            verbatimConstraint: input.verbatimConstraint ?? current.verbatimConstraint,
            status: nextStatus,
            evidenceRef: nextEvidence,
            revision: current.revision + 1,
            createdAt: current.createdAt,
            updatedAt: "2026-12-15T00:05:00Z"
        )
        list[idx] = updated
        itemsBySession[sessionId] = list
        recordHistory(sessionId: sessionId, item: updated, action: "transition", fromStatus: current.status)
        let result = SessionWorkItemMutationResult(
            sessionId: sessionId,
            workItem: updated,
            workItems: list,
            seq: transitionCalls,
            deduplicated: false,
            completionAuthority: "af_run_done",
            isRunDoneTruth: false
        )
        transitionReceipts[input.idempotencyKey] = (fingerprint, result)
        return result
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

    @MainActor
    func testCreateAndTransitionIdempotencyKeysReuseOnRetryAndRotateOnChangeOrSuccess() async {
        let repo = FakeSessionWorkItemsRepository()
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        await repo.setFailNextCreateError(
            DomainError.transportFailure(.timedOut, "The request timed out."),
            commitBeforeThrowing: true
        )
        let firstAttempt = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "할 일 A",
            assignee: "   ",
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertFalse(firstAttempt)
        XCTAssertEqual(vm.errorMessage?.contains("timed out"), false)
        XCTAssertTrue(vm.items.isEmpty)

        let retrySame = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "  할 일 A  ",
            assignee: nil,
            verbatimConstraint: "  ",
            repository: repo
        )
        XCTAssertTrue(retrySame)
        XCTAssertEqual(vm.items.count, 1)

        let intentionalDuplicate = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "할 일 A",
            assignee: nil,
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertTrue(intentionalDuplicate)
        XCTAssertEqual(vm.items.count, 2)

        await repo.setFailNextCreateError(
            DomainError.transportFailure(.connectionLost, "Connection lost"),
            commitBeforeThrowing: false
        )
        let failedB = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "할 일 B",
            assignee: nil,
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertFalse(failedB)

        let changedToC = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "할 일 C",
            assignee: nil,
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertTrue(changedToC)
        XCTAssertEqual(vm.items.count, 3)

        let createKeys = await repo.createIdempotencyKeys
        XCTAssertEqual(createKeys.count, 5)
        XCTAssertEqual(createKeys[0], createKeys[1])
        XCTAssertNotEqual(createKeys[2], createKeys[1])
        XCTAssertNotEqual(createKeys[4], createKeys[3])

        let firstItem = vm.items[0]
        await repo.setFailNextTransitionError(
            DomainError.transportFailure(.timedOut, "The request timed out.")
        )
        let trFail = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: firstItem,
            to: .inProgress,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertFalse(trFail)
        let trRetry = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: firstItem,
            to: .inProgress,
            evidenceRef: "   ",
            repository: repo
        )
        XCTAssertTrue(trRetry)
        let trKeys = await repo.transitionIdempotencyKeys
        XCTAssertEqual(trKeys.count, 2)
        XCTAssertEqual(trKeys[0], trKeys[1])

        let revKey = SessionWorkItemsPolicy.transitionIdempotencyKey(
            sessionId: "sess-1",
            workItemId: firstItem.id,
            expectedRevision: 2,
            status: .inProgress,
            evidenceRef: nil
        )
        let statusKey = SessionWorkItemsPolicy.transitionIdempotencyKey(
            sessionId: "sess-1",
            workItemId: firstItem.id,
            expectedRevision: 1,
            status: .blocked,
            evidenceRef: nil
        )
        let evidenceKey = SessionWorkItemsPolicy.transitionIdempotencyKey(
            sessionId: "sess-1",
            workItemId: firstItem.id,
            expectedRevision: 1,
            status: .verifiedDone,
            evidenceRef: "commit:1"
        )
        let otherEvidenceKey = SessionWorkItemsPolicy.transitionIdempotencyKey(
            sessionId: "sess-1",
            workItemId: firstItem.id,
            expectedRevision: 1,
            status: .verifiedDone,
            evidenceRef: "commit:2"
        )
        XCTAssertNotEqual(trKeys[0], revKey)
        XCTAssertNotEqual(trKeys[0], statusKey)
        XCTAssertNotEqual(evidenceKey, otherEvidenceKey)
    }

    @MainActor
    func testStaleLoadDoesNotOverwriteSavedMutationAndRejectsLowerRevisions() async {
        let repo = FakeSessionWorkItemsRepository()
        let rev1 = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "버전 유지 항목",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [rev1])
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        await repo.setDelay(100_000_000, for: "sess-1")
        let slowLoad = Task {
            await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)
        }
        await repo.waitForFetchStart(sessionId: "sess-1")

        let transitioned = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: rev1,
            to: .inProgress,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertTrue(transitioned)
        let created = await vm.createItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            title: "새로 추가된 항목",
            assignee: nil,
            verbatimConstraint: nil,
            repository: repo
        )
        XCTAssertTrue(created)
        await slowLoad.value

        XCTAssertEqual(vm.items.count, 2)
        XCTAssertEqual(vm.items.first?.revision, 2)
        XCTAssertEqual(vm.items.first?.status, .inProgress)

        await repo.setDelay(0, for: "sess-1")
        await repo.seed(sessionId: "sess-1", items: [rev1])
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        XCTAssertEqual(vm.items.first?.id, "wi-1")
        XCTAssertEqual(vm.items.first?.revision, 2)
        XCTAssertEqual(vm.items.first?.status, .inProgress)
    }

    @MainActor
    func testReopenRefusalMessagesAndConflictDraftPreservation() async throws {
        let repo = FakeSessionWorkItemsRepository()
        let doneItem = SessionWorkItem(
            id: "wi-done",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "끝낸 할 일",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .verifiedDone,
            evidenceRef: "commit:old",
            revision: 2,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:02:00Z"
        )
        let droppedItem = SessionWorkItem(
            id: "wi-drop",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "뺀 할 일",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .droppedByUser,
            evidenceRef: nil,
            revision: 2,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:02:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [doneItem, droppedItem])
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)

        let roBlocked = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: false,
            item: doneItem,
            to: .open,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertFalse(roBlocked)
        let callsAfterRo = await repo.transitionCalls
        XCTAssertEqual(callsAfterRo, 0)

        let reopenedDone = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: doneItem,
            to: .open,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertTrue(reopenedDone)
        XCTAssertEqual(vm.items.first(where: { $0.id == "wi-done" })?.status, .open)
        XCTAssertEqual(vm.items.first(where: { $0.id == "wi-done" })?.revision, 3)
        XCTAssertNil(vm.items.first(where: { $0.id == "wi-done" })?.evidenceRef)

        let reopenedDrop = await vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: droppedItem,
            to: .open,
            evidenceRef: nil,
            repository: repo
        )
        XCTAssertTrue(reopenedDrop)
        XCTAssertEqual(vm.items.first(where: { $0.id == "wi-drop" })?.status, .open)
        XCTAssertEqual(vm.items.first(where: { $0.id == "wi-drop" })?.revision, 3)

        let revErr = DomainError.serverRefused(
            code: "work_item_revision_conflict",
            message: "Stale work item transition for 'wi-done': expected revision 1, current revision is 2"
        )
        let depErr = DomainError.serverRefused(
            code: "work_item_unmet_dependencies",
            message: "Work item 'wi-done' cannot transition to verified_done while dependency 'wi-0' is 'open'"
        )
        let revivalErr = DomainError.serverRefused(
            code: "work_item_terminal_revival_blocked",
            message: "Work item 'wi-done' is already terminal ('verified_done') and reopen is disallowed"
        )
        let idemErr = DomainError.serverRefused(
            code: "work_item_idempotency_conflict",
            message: "Idempotency key reused with different payload"
        )
        let archivedErr = DomainError.serverRefused(
            code: "session_archived",
            message: "Session 'sess-1' is archived and read-only"
        )
        let unknownErr = DomainError.serverRefused(
            code: "unexpected_error",
            message: "Database locked"
        )

        XCTAssertTrue(SessionWorkItemsPolicy.isStaleRevisionConflict(revErr))
        XCTAssertFalse(SessionWorkItemsPolicy.isStaleRevisionConflict(depErr))
        XCTAssertFalse(SessionWorkItemsPolicy.isStaleRevisionConflict(revivalErr))
        XCTAssertFalse(SessionWorkItemsPolicy.isStaleRevisionConflict(idemErr))
        XCTAssertFalse(SessionWorkItemsPolicy.isStaleRevisionConflict(archivedErr))

        let revMsg = SessionWorkItemsPolicy.userFacingError(revErr)
        let depMsg = SessionWorkItemsPolicy.userFacingError(depErr)
        let revivalMsg = SessionWorkItemsPolicy.userFacingError(revivalErr)
        let idemMsg = SessionWorkItemsPolicy.userFacingError(idemErr)
        let unknownMsg = SessionWorkItemsPolicy.userFacingError(unknownErr)

        XCTAssertNotEqual(revMsg, depMsg)
        XCTAssertNotEqual(depMsg, revivalMsg)
        XCTAssertNotEqual(revMsg, revivalMsg)
        XCTAssertFalse(revMsg.contains("Stale"))
        XCTAssertFalse(depMsg.contains("dependency"))
        XCTAssertFalse(revivalMsg.contains("terminal"))
        XCTAssertFalse(idemMsg.contains("Idempotency"))
        XCTAssertFalse(unknownMsg.contains("Database locked"))

        let staleRev3 = try XCTUnwrap(vm.items.first(where: { $0.id == "wi-done" }))
        let remoteRev4 = SessionWorkItem(
            id: "wi-done",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "끝낸 할 일",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .inProgress,
            evidenceRef: nil,
            revision: 4,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:04:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [remoteRev4, vm.items.first(where: { $0.id == "wi-drop" }) ?? droppedItem])
        vm.setEvidenceDraft("커밋 abc 로그 확인", forItemId: "wi-done")

        let conflictOutcome = await vm.submitVerification(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: staleRev3,
            evidenceRef: vm.evidenceDraft(for: staleRev3),
            repository: repo
        )
        XCTAssertEqual(conflictOutcome, .dismissedForConflict)

        let refreshedRev4 = try XCTUnwrap(vm.items.first(where: { $0.id == "wi-done" }))
        XCTAssertEqual(refreshedRev4.revision, 4)
        XCTAssertEqual(vm.evidenceDraft(for: refreshedRev4), "커밋 abc 로그 확인")

        let retryOutcome = await vm.submitVerification(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: refreshedRev4,
            evidenceRef: vm.evidenceDraft(for: refreshedRev4),
            repository: repo
        )
        XCTAssertEqual(retryOutcome, .succeeded)
        XCTAssertNil(vm.evidenceDraftsByItemId["wi-done"])
        XCTAssertEqual(vm.items.first(where: { $0.id == "wi-done" })?.evidenceRef, "커밋 abc 로그 확인")
    }

    @MainActor
    func testRenderWorkItemsSectionExpandedAtNarrowWidths() async throws {
        let repo = FakeSessionWorkItemsRepository()
        await repo.seed(sessionId: "sess-1", items: [
            SessionWorkItem(
                id: "wi-open",
                sessionId: "sess-1",
                projectId: "proj-1",
                originTurnSeq: 1,
                title: "남은 할 일 확인하기",
                assignee: "담당자",
                dependsOn: [],
                verbatimConstraint: "기존 테스트 통과 유지",
                status: .inProgress,
                evidenceRef: nil,
                revision: 2,
                createdAt: "2026-12-15T00:00:00Z",
                updatedAt: "2026-12-15T00:02:00Z"
            ),
            SessionWorkItem(
                id: "wi-done",
                sessionId: "sess-1",
                projectId: "proj-1",
                originTurnSeq: 1,
                title: "끝낸 할 일 다시 열기 버튼 확인",
                assignee: nil,
                dependsOn: [],
                verbatimConstraint: nil,
                status: .verifiedDone,
                evidenceRef: "commit-abc-log",
                revision: 4,
                createdAt: "2026-12-15T00:00:00Z",
                updatedAt: "2026-12-15T00:04:00Z"
            ),
            SessionWorkItem(
                id: "wi-drop",
                sessionId: "sess-1",
                projectId: "proj-1",
                originTurnSeq: 2,
                title: "제외된 항목도 다시 열기 가능",
                assignee: nil,
                dependsOn: [],
                verbatimConstraint: nil,
                status: .droppedByUser,
                evidenceRef: nil,
                revision: 3,
                createdAt: "2026-12-15T00:00:00Z",
                updatedAt: "2026-12-15T00:03:00Z"
            )
        ])
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", authContextKey: "host-a:rw", repository: repo)
        XCTAssertEqual(vm.items.count, 3)
        XCTAssertEqual(vm.items.filter { $0.status.isTerminal }.count, 2)
        XCTAssertFalse(vm.isRunDoneTruth)

        #if canImport(AppKit)
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_WORK_ITEMS_DIR"],
              !outputDir.isEmpty else {
            return
        }
        try FileManager.default.createDirectory(atPath: outputDir, withIntermediateDirectories: true)

        let configs: [(String, ColorScheme, CGFloat, Bool)] = [
            ("work-items-light-320.png", .light, 320, true),
            ("work-items-dark-320.png", .dark, 320, true),
            ("work-items-light-375.png", .light, 375, true),
            ("work-items-dark-375.png", .dark, 375, true),
            ("work-items-readonly-light-320.png", .light, 320, false),
            ("work-items-readonly-dark-320.png", .dark, 320, false),
            ("work-items-readonly-light-375.png", .light, 375, false),
            ("work-items-readonly-dark-375.png", .dark, 375, false)
        ]

        for (name, scheme, width, canMutate) in configs {
            let palette = AgentFlowPalette.resolved(for: scheme)
            let authKey = canMutate ? "host-a:rw" : "host-a:ro"
            let captureVm = SessionWorkItemsViewModel()
            await captureVm.load(sessionId: "sess-1", hostId: "host-a", authContextKey: authKey, repository: repo)
            let view = SessionWorkItemsSectionView(
                sessionId: "sess-1",
                hostId: "host-a",
                canMutate: canMutate,
                initialExpanded: true,
                initialViewModel: captureVm
            )
            .padding(AgentFlowSpace.u3)
            .frame(width: width)
            .fixedSize(horizontal: false, vertical: true)
            .background(palette.bg)
            .environment(\.colorScheme, scheme)

            let renderer = ImageRenderer(content: view)
            renderer.proposedSize = ProposedViewSize(width: width, height: nil)
            renderer.scale = 2
            guard let cgImage = renderer.cgImage else {
                XCTFail("Failed to render \(name)")
                continue
            }
            let rep = NSBitmapImageRep(cgImage: cgImage)
            guard let png = rep.representation(using: .png, properties: [:]) else {
                XCTFail("Failed to encode \(name)")
                continue
            }
            try png.write(to: URL(fileURLWithPath: "\(outputDir)/\(name)"))
        }
        #endif
    }

    @MainActor
    func testRefreshRequestedDuringMutationReloadsOnceAfterSave() async throws {
        let repo = FakeSessionWorkItemsRepository()
        let item = SessionWorkItem(
            id: "wi-1",
            sessionId: "sess-1",
            projectId: "proj-1",
            originTurnSeq: 1,
            title: "저장 중 새로고침",
            assignee: nil,
            dependsOn: [],
            verbatimConstraint: nil,
            status: .open,
            evidenceRef: nil,
            revision: 1,
            createdAt: "2026-12-15T00:00:00Z",
            updatedAt: "2026-12-15T00:00:00Z"
        )
        await repo.seed(sessionId: "sess-1", items: [item])
        let vm = SessionWorkItemsViewModel()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)
        let fetchesBeforeSave = await repo.fetchCalls
        await repo.setTransitionDelay(120_000_000)

        async let saveTask: Bool = vm.transitionItem(
            sessionId: "sess-1",
            hostId: "host-a",
            canMutate: true,
            item: item,
            to: .inProgress,
            evidenceRef: nil,
            repository: repo
        )
        await repo.waitForTransitionStart()
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)
        await vm.load(sessionId: "sess-1", hostId: "host-a", repository: repo)
        let saved = await saveTask
        XCTAssertTrue(saved)
        let fetchesAfterSave = await repo.fetchCalls
        XCTAssertEqual(fetchesAfterSave - fetchesBeforeSave, 1)
        XCTAssertEqual(vm.items.first?.revision, 2)
        XCTAssertEqual(vm.items.first?.status, .inProgress)
    }
}
