@testable import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest

private actor FakeSwarmBatchRepository: SwarmBatchRepository {
    struct ApproveCall: Equatable, Sendable {
        let projectId: String
        let batchId: String
        let planSha: String
        let compositionsShown: Bool
    }

    struct ReviseCall: Equatable, Sendable {
        let projectId: String
        let batchId: String
        let planSha: String
        let baseOid: String?
        let slices: [SwarmPlanSliceEdit]
    }

    struct ListCall: Equatable, Sendable {
        let state: String
        let limit: Int
    }

    private var listQueue: [Result<[SwarmPlanBatch], Error>]
    private var defaultList: [SwarmPlanBatch]
    private var proposedList: [SwarmPlanBatch]?
    private var failNextListError: Error?
    private var approveQueue: [Result<SwarmPlanDecisionResult, Error>]
    private var approveContinuation: CheckedContinuation<Void, Never>?
    private var onApproveStarted: (@Sendable () -> Void)?
    private var rejectResult: Result<SwarmPlanDecisionResult, Error>
    private var reviseResult: Result<SwarmPlanBatch, Error>
    private var retryResult: Result<SwarmPlanRetryResult, Error>

    private(set) var listCallCount = 0
    private(set) var listCalls: [ListCall] = []
    private(set) var approveCalls: [ApproveCall] = []
    private(set) var rejectCallCount = 0
    private(set) var reviseCalls: [ReviseCall] = []
    private(set) var retryCallCount = 0

    init(
        batches: [SwarmPlanBatch] = [],
        proposedBatches: [SwarmPlanBatch]? = nil,
        listQueue: [Result<[SwarmPlanBatch], Error>] = [],
        approveQueue: [Result<SwarmPlanDecisionResult, Error>] = [],
        rejectResult: Result<SwarmPlanDecisionResult, Error> = .success(SwarmPlanDecisionResult(slices: [])),
        reviseResult: Result<SwarmPlanBatch, Error>? = nil,
        retryResult: Result<SwarmPlanRetryResult, Error> = .success(
            SwarmPlanRetryResult(slices: [], retried: [], preserved: [], unknown: [], excludedCancelled: [])
        )
    ) {
        self.defaultList = batches
        self.proposedList = proposedBatches
        self.listQueue = listQueue
        self.approveQueue = approveQueue
        self.rejectResult = rejectResult
        self.reviseResult = reviseResult ?? .success(
            batches.first ?? SwarmPlanBatch(batchId: "b", planSha: "s2", state: "proposed", baseOid: "oid", slices: [])
        )
        self.retryResult = retryResult
    }

    func setDefaultList(_ batches: [SwarmPlanBatch]) {
        defaultList = batches
    }

    func setFailNextListError(_ error: Error?) {
        failNextListError = error
    }

    func waitForApproveGate(started: @escaping @Sendable () -> Void) {
        onApproveStarted = started
    }

    func releaseApproveGate() {
        approveContinuation?.resume()
        approveContinuation = nil
    }

    func listBatches(projectId: String, state: String, limit: Int) async throws -> [SwarmPlanBatch] {
        listCallCount += 1
        listCalls.append(ListCall(state: state, limit: limit))
        if let failNextListError {
            throw failNextListError
        }
        if !listQueue.isEmpty {
            return try listQueue.removeFirst().get()
        }
        if state == "proposed", let proposedList {
            return proposedList
        }
        return defaultList
    }

    func inspectBatch(projectId: String, batchId: String) async throws -> SwarmPlanBatch {
        if let match = defaultList.first(where: { $0.batchId == batchId }) {
            return match
        }
        throw DomainError.serverRefused(code: "plan_not_found", message: "not found")
    }

    func approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Bool
    ) async throws -> SwarmPlanDecisionResult {
        approveCalls.append(
            ApproveCall(
                projectId: projectId,
                batchId: batchId,
                planSha: planSha,
                compositionsShown: compositionsShown
            )
        )
        if let onApproveStarted {
            self.onApproveStarted = nil
            onApproveStarted()
            await withCheckedContinuation { continuation in
                self.approveContinuation = continuation
            }
        }
        if !approveQueue.isEmpty {
            return try approveQueue.removeFirst().get()
        }
        return SwarmPlanDecisionResult(slices: [])
    }

    func rejectBatch(projectId: String, batchId: String, planSha: String) async throws -> SwarmPlanDecisionResult {
        rejectCallCount += 1
        return try rejectResult.get()
    }

    func reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: [SwarmPlanSliceEdit]
    ) async throws -> SwarmPlanBatch {
        reviseCalls.append(
            ReviseCall(projectId: projectId, batchId: batchId, planSha: planSha, baseOid: baseOid, slices: slices)
        )
        return try reviseResult.get()
    }

    func retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: [String]?
    ) async throws -> SwarmPlanRetryResult {
        retryCallCount += 1
        return try retryResult.get()
    }
}

final class SwarmPlanApprovalTests: XCTestCase {
    private static func sampleBatch(
        batchId: String = "batch-1",
        planSha: String = "sha-v1-1234567890",
        state: String = "proposed",
        effort: String? = "high",
        composition: SwarmPlanComposition? = SwarmPlanComposition(
            selector: ".agent-flow/compositions/demo-flow.yaml",
            label: "데모 흐름",
            disposition: "managed",
            sha256: "abcdef0123456789extra"
        ),
        provider: String = "brand-new-cli",
        retryable: Bool = false
    ) -> SwarmPlanBatch {
        SwarmPlanBatch(
            batchId: batchId,
            planSha: planSha,
            state: state,
            baseOid: "0123456789abcdef",
            slices: [
                SwarmPlanSlice(
                    ref: "slice-a",
                    sliceId: "sid-1",
                    task: "휴대폰 승인 카드 wiring 구현",
                    ownedPaths: ["mobile/ios/A.swift"],
                    acceptanceCommand: "swift test",
                    provider: provider,
                    model: "model-x",
                    effort: effort,
                    composition: composition,
                    state: state == "proposed" ? "proposed" : "failed",
                    status: state == "proposed" ? "proposed" : "failed",
                    retryable: retryable
                ),
            ]
        )
    }

    func testReviseSliceEncodingDistinguishesKeepClearAndSet() throws {
        let dto = SwarmPlanReviseRequestDTO(
            planSha: "sha-1",
            baseOid: "oid-1",
            slices: [
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "keep-all",
                        task: "t1",
                        ownedPaths: ["a.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .keep,
                        composition: .keep
                    )
                ),
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "clear-both",
                        task: "t2",
                        ownedPaths: ["b.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .clear,
                        composition: .clear
                    )
                ),
                SwarmPlanReviseSliceRequestDTO(
                    SwarmPlanSliceEdit(
                        ref: "set-both",
                        task: "t3",
                        ownedPaths: ["c.swift"],
                        acceptanceCommand: "swift test",
                        provider: "brand-new-cli",
                        model: "m1",
                        effort: .set("low"),
                        composition: .set(".agent-flow/compositions/next.yaml")
                    )
                ),
            ]
        )

        let data = try JSONEncoder().encode(dto)
        let root = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        let slices = try XCTUnwrap(root["slices"] as? [[String: Any]])
        XCTAssertEqual(slices.count, 3)

        XCTAssertFalse(slices[0].keys.contains("effort"))
        XCTAssertFalse(slices[0].keys.contains("composition"))

        XCTAssertTrue(slices[1].keys.contains("effort"))
        XCTAssertTrue(slices[1]["effort"] is NSNull)
        XCTAssertTrue(slices[1].keys.contains("composition"))
        XCTAssertTrue(slices[1]["composition"] is NSNull)

        XCTAssertEqual(slices[2]["effort"] as? String, "low")
        XCTAssertEqual(slices[2]["composition"] as? String, ".agent-flow/compositions/next.yaml")
    }

    func testBatchDtoDecodesCompactReviseResponseWithoutRuntimeFields() throws {
        let json = """
        {
          "batchId": "b-1",
          "planSha": "sha-2",
          "previousPlanSha": "sha-1",
          "state": "proposed",
          "baseOid": "abc",
          "slices": [
            {
              "ref": "s1",
              "task": "check",
              "ownedPaths": ["x.swift"],
              "acceptanceCommand": "true",
              "provider": "brand-new-cli",
              "model": "m2",
              "effort": null,
              "composition": null
            }
          ]
        }
        """
        let batch = try JSONDecoder().decode(SwarmPlanBatchDTO.self, from: Data(json.utf8)).toDomain()
        XCTAssertEqual(batch.batchId, "b-1")
        XCTAssertEqual(batch.previousPlanSha, "sha-1")
        XCTAssertEqual(batch.slices.first?.effortDisplayLabel, "기본")
        XCTAssertNil(batch.slices.first?.composition)
        XCTAssertFalse(batch.hasCompositions)
        XCTAssertEqual(batch.slices.first?.provider, "brand-new-cli")
    }

    @MainActor
    func testApproveSendsCompositionsShownOnlyAfterDisplayForCurrentSha() async {
        let v1 = Self.sampleBatch(planSha: "sha-v1")
        let v2 = Self.sampleBatch(planSha: "sha-v2")
        let repo = FakeSwarmBatchRepository(batches: [v1])
        let vm = SwarmPlanViewModel()

        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        let firstOk = await vm.approve(batch: v1, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(firstOk)

        vm.markCompositionsShown(for: v1)
        let secondOk = await vm.approve(batch: v1, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(secondOk)

        let thirdOk = await vm.approve(batch: v2, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertTrue(thirdOk)

        let calls = await repo.approveCalls
        XCTAssertEqual(calls.map(\.compositionsShown), [false, true, false])
    }

    @MainActor
    func testConflictErrorsReloadOnceWithoutAutoRetry() async {
        for code in ["composition_changed", "composition_not_shown", "plan_sha_mismatch", "plan_already_consumed"] {
            let batch = Self.sampleBatch()
            let repo = FakeSwarmBatchRepository(
                batches: [batch],
                approveQueue: [.failure(DomainError.serverRefused(code: code, message: "conflict"))]
            )
            let vm = SwarmPlanViewModel()
            await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
            vm.markCompositionsShown(for: batch)

            let ok = await vm.approve(batch: batch, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
            XCTAssertFalse(ok)
            XCTAssertEqual(vm.reloadCountForConflict, 1)
            let approveCount = await repo.approveCalls.count
            let allListCount = await repo.listCalls.filter { $0.state == "all" }.count
            let proposedListCount = await repo.listCalls.filter { $0.state == "proposed" }.count
            XCTAssertEqual(approveCount, 1)
            XCTAssertEqual(allListCount, 2)
            XCTAssertEqual(proposedListCount, 2)
            XCTAssertEqual(vm.actionError, SwarmPlanErrorCopy.messageKo(code: code))
        }
    }

    @MainActor
    func testReadonlyAndProjectNotFoundBlockAndExplain() async {
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .readonly, estopActive: false, hostMode: nil, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: true, hostMode: nil, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .quarantine, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .adopting, isOffline: false))
        XCTAssertFalse(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: nil, isOffline: true))
        XCTAssertTrue(SwarmPlanViewModel.canMutate(scope: .standard, estopActive: false, hostMode: .normal, isOffline: false))

        let repo = FakeSwarmBatchRepository(
            listQueue: [.failure(DomainError.serverRefused(code: "project_not_found", message: "missing"))]
        )
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-hidden", authContextKey: "host-a", repository: repo)
        XCTAssertEqual(vm.loadErrorCode, "project_not_found")
        XCTAssertEqual(vm.loadError, "이 연결에서 볼 수 없는 프로젝트예요.")
    }

    @MainActor
    func testCompositionMetadataFormatting() {
        let comp = SwarmPlanComposition(
            selector: ".agent-flow/compositions/demo-flow.yaml",
            label: "데모 흐름",
            disposition: "managed",
            sha256: "0123456789abcdef9999"
        )
        XCTAssertEqual(comp.filename, "demo-flow.yaml")
        XCTAssertEqual(comp.sha256Prefix, "0123456789ab")
        XCTAssertEqual(comp.dispositionLabelKo, "관리")
        XCTAssertEqual(SwarmPlanComposition(selector: "a.yaml", label: "A", disposition: "pr", sha256: "1").dispositionLabelKo, "PR")
        XCTAssertEqual(SwarmPlanComposition(selector: "b.yaml", label: "B", disposition: "report", sha256: "1").dispositionLabelKo, "보고")
        XCTAssertEqual(SwarmPlanComposition(selector: "c.yaml", label: "C", disposition: "custom", sha256: "1").dispositionLabelKo, "custom")
    }

    @MainActor
    func testPmListFiltersCompletedAndRejectedBatches() async {
        let states = ["proposed", "active", "partial_failure", "conflict", "completed", "rejected"]
        let all = states.map { Self.sampleBatch(batchId: "b-\($0)", state: $0) }
        let repo = FakeSwarmBatchRepository(batches: all)
        let vm = SwarmPlanViewModel()

        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        XCTAssertEqual(vm.batches.map(\.state), ["proposed", "active", "partial_failure", "conflict"])
    }

    @MainActor
    func testCompositionChangedReloadFailureShowsHonestCopy() async {
        let batch = Self.sampleBatch()
        let repo = FakeSwarmBatchRepository(
            batches: [batch],
            approveQueue: [.failure(DomainError.serverRefused(code: "composition_changed", message: "changed"))]
        )
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        vm.markCompositionsShown(for: batch)
        await repo.setFailNextListError(DomainError.networkFailure("offline"))

        let ok = await vm.approve(batch: batch, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertFalse(ok)
        XCTAssertEqual(vm.reloadCountForConflict, 1)
        XCTAssertEqual(vm.actionError, SwarmPlanErrorCopy.conflictMessageKo(code: "composition_changed", reloaded: false))
        XCTAssertTrue(vm.actionError?.contains("불러오지 못했어요") == true)
    }

    @MainActor
    func testSameBatchIdWithRevisedPlanShaRequiresAndAcceptsFreshShownKey() async {
        let v1 = Self.sampleBatch(batchId: "batch-same", planSha: "sha-v1")
        let v2 = Self.sampleBatch(batchId: "batch-same", planSha: "sha-v2")
        let repo = FakeSwarmBatchRepository(batches: [v1], reviseResult: .success(v2))
        let vm = SwarmPlanViewModel()

        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        vm.markCompositionsShown(for: v1)
        XCTAssertTrue(vm.hasShownCompositions(for: v1))
        XCTAssertFalse(vm.hasShownCompositions(for: v2))

        await repo.setDefaultList([v2])
        let revised = await vm.revise(
            batch: v1,
            edits: [SwarmPlanSliceEdit(slice: v1.slices[0])],
            projectId: "proj-1",
            authContextKey: "host-a",
            repository: repo,
            canMutate: true
        )
        XCTAssertTrue(revised)
        XCTAssertEqual(vm.batches.first?.compositionViewKey, "batch-same:sha-v2")
        XCTAssertFalse(vm.hasShownCompositions(for: v2))

        vm.markCompositionsShown(for: v2)
        XCTAssertTrue(vm.hasShownCompositions(for: v2))
        let approved = await vm.approve(
            batch: v2,
            projectId: "proj-1",
            authContextKey: "host-a",
            repository: repo,
            canMutate: true
        )
        XCTAssertTrue(approved)
        let calls = await repo.approveCalls
        XCTAssertEqual(calls.map(\.planSha), ["sha-v2"])
        XCTAssertEqual(calls.map(\.compositionsShown), [true])
    }

    @MainActor
    func testEditSheetRejectsBlankRequiredFields() {
        let valid = SwarmPlanSliceEdit(
            ref: "s1",
            task: "work",
            ownedPaths: ["a.swift"],
            acceptanceCommand: "true",
            provider: "brand-new-cli",
            model: "m1"
        )
        XCTAssertTrue(SwarmPlanEditSheet.canSaveEdits(slices: [valid], canMutate: true, isSaving: false))
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [], canMutate: true, isSaving: false))
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [valid], canMutate: false, isSaving: false))
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [valid], canMutate: true, isSaving: true))

        var blankTask = valid
        blankTask.task = "   "
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [blankTask], canMutate: true, isSaving: false))

        var blankProvider = valid
        blankProvider.provider = ""
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [blankProvider], canMutate: true, isSaving: false))

        var blankModel = valid
        blankModel.model = "\n"
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [blankModel], canMutate: true, isSaving: false))

        var blankEffort = valid
        blankEffort.effort = .set("   ")
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [blankEffort], canMutate: true, isSaving: false))

        var blankComposition = valid
        blankComposition.composition = .set("")
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [blankComposition], canMutate: true, isSaving: false))

        var clearedOptional = valid
        clearedOptional.effort = .clear
        clearedOptional.composition = .clear
        XCTAssertTrue(SwarmPlanEditSheet.canSaveEdits(slices: [clearedOptional], canMutate: true, isSaving: false))

        var defaultNilWithBlankCommand = valid
        defaultNilWithBlankCommand.completion = nil
        defaultNilWithBlankCommand.acceptanceCommand = "   "
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [defaultNilWithBlankCommand], canMutate: true, isSaving: false))

        var checksWithBlankCommand = valid
        checksWithBlankCommand.completion = "checks"
        checksWithBlankCommand.acceptanceCommand = "   "
        XCTAssertFalse(SwarmPlanEditSheet.canSaveEdits(slices: [checksWithBlankCommand], canMutate: true, isSaving: false))

        var humanChoiceWithBlankCommand = valid
        humanChoiceWithBlankCommand.completion = "human_choice"
        humanChoiceWithBlankCommand.acceptanceCommand = ""
        XCTAssertTrue(SwarmPlanEditSheet.canSaveEdits(slices: [humanChoiceWithBlankCommand], canMutate: true, isSaving: false))

        var humanApprovalWithBlankCommand = valid
        humanApprovalWithBlankCommand.completion = "human_approval"
        humanApprovalWithBlankCommand.acceptanceCommand = ""
        XCTAssertTrue(SwarmPlanEditSheet.canSaveEdits(slices: [humanApprovalWithBlankCommand], canMutate: true, isSaving: false))
    }

    func testSliceLabelAndToneUseStatusWithStateFallback() {
        let proposed = SwarmPlanSlice(
            ref: "s1",
            sliceId: "sid-1",
            task: "t",
            ownedPaths: ["a.swift"],
            acceptanceCommand: "true",
            provider: "claude",
            model: "sonnet",
            effort: nil,
            composition: nil,
            state: "scoped",
            status: "proposed",
            retryable: false
        )
        XCTAssertEqual(proposed.stateLabelKo, "승인 대기")
        XCTAssertEqual(proposed.statusTone, .needs)

        let failed = SwarmPlanSlice(
            ref: "s2",
            sliceId: "sid-2",
            task: "t",
            ownedPaths: ["b.swift"],
            acceptanceCommand: "true",
            provider: "claude",
            model: "sonnet",
            effort: nil,
            composition: nil,
            state: "submitted",
            status: "failed",
            retryable: true
        )
        XCTAssertEqual(failed.stateLabelKo, "실패")
        XCTAssertEqual(failed.statusTone, .failed)

        let emptyStatus = SwarmPlanSlice(
            ref: "s3",
            sliceId: "sid-3",
            task: "t",
            ownedPaths: ["c.swift"],
            acceptanceCommand: "true",
            provider: "claude",
            model: "sonnet",
            effort: nil,
            composition: nil,
            state: "proposed",
            status: "",
            retryable: false
        )
        XCTAssertEqual(emptyStatus.stateLabelKo, "승인 대기")
        XCTAssertEqual(emptyStatus.statusTone, .needs)
    }

    @MainActor
    func testOlderProposedBatchIsMergedWhenRecentTwentyAreCompleted() async {
        let olderProposed = Self.sampleBatch(batchId: "old-proposed", state: "proposed")
        let recentCompleted = (0..<20).map { Self.sampleBatch(batchId: "done-\($0)", state: "completed") }
        let repo = FakeSwarmBatchRepository(
            batches: recentCompleted,
            proposedBatches: [olderProposed]
        )
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        XCTAssertEqual(vm.batches.map(\.batchId), ["old-proposed"])
    }

    @MainActor
    func testInFlightBatchLocksActionsAcrossAllCards() async {
        let batchA = Self.sampleBatch(batchId: "batch-a")
        let batchB = Self.sampleBatch(batchId: "batch-b")
        let repo = FakeSwarmBatchRepository(batches: [batchA, batchB])
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)
        let started = expectation(description: "approve-started")
        await repo.waitForApproveGate {
            started.fulfill()
        }
        let approveTask = Task {
            await vm.approve(batch: batchA, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        }
        await fulfillment(of: [started], timeout: 2.0)
        XCTAssertEqual(vm.inFlightBatchId, "batch-a")
        XCTAssertTrue(SwarmPlanSection.isActionDisabled(canMutate: true, inFlightBatchId: vm.inFlightBatchId))
        let secondOk = await vm.approve(batch: batchB, projectId: "proj-1", authContextKey: "host-a", repository: repo, canMutate: true)
        XCTAssertFalse(secondOk)
        await repo.releaseApproveGate()
        let firstOk = await approveTask.value
        XCTAssertTrue(firstOk)
        XCTAssertNil(vm.inFlightBatchId)
        XCTAssertFalse(SwarmPlanSection.isActionDisabled(canMutate: true, inFlightBatchId: vm.inFlightBatchId))
        let callCount = await repo.approveCalls.count
        XCTAssertEqual(callCount, 1)
    }

    @MainActor
    func testCaptureSwarmPlanCardImagesIfRequested() async throws {
        #if os(macOS)
        guard let outputDir = ProcessInfo.processInfo.environment["AF_CAPTURE_SWARM_PLAN_DIR"],
              !outputDir.isEmpty else {
            return
        }
        let dirURL = URL(fileURLWithPath: outputDir, isDirectory: true)
        try FileManager.default.createDirectory(at: dirURL, withIntermediateDirectories: true)

        let batch = Self.sampleBatch()
        let repo = FakeSwarmBatchRepository(batches: [batch])
        let vm = SwarmPlanViewModel()
        await vm.load(projectId: "proj-1", authContextKey: "host-a", repository: repo)

        let widths: [CGFloat] = [320, 375]
        let schemes: [(String, ColorScheme)] = [("light", .light), ("dark", .dark)]
        func saveImage<V: View>(_ view: V, width: CGFloat, filename: String) throws {
            let renderer = ImageRenderer(content: view)
            renderer.scale = 2.0
            renderer.proposedSize = ProposedViewSize(width: width, height: nil)
            let cgImage = try XCTUnwrap(renderer.cgImage)
            let nsImage = NSImage(cgImage: cgImage, size: NSSize(width: cgImage.width, height: cgImage.height))
            let tiff = try XCTUnwrap(nsImage.tiffRepresentation)
            let bitmap = try XCTUnwrap(NSBitmapImageRep(data: tiff))
            let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            try png.write(to: dirURL.appendingPathComponent(filename))
        }
        func saveHostedImage<V: View>(_ view: V, width: CGFloat, scheme: ColorScheme, filename: String) throws {
            let hosting = NSHostingView(rootView: view)
            hosting.appearance = NSAppearance(named: scheme == .dark ? .darkAqua : .aqua)
            hosting.frame = NSRect(x: 0, y: 0, width: width, height: 1000)
            hosting.layoutSubtreeIfNeeded()
            let targetHeight = max(hosting.fittingSize.height, 420)
            hosting.frame = NSRect(x: 0, y: 0, width: width, height: targetHeight)
            let window = NSWindow(
                contentRect: hosting.frame,
                styleMask: [.borderless],
                backing: .buffered,
                defer: false
            )
            window.appearance = hosting.appearance
            window.contentView = hosting
            hosting.layoutSubtreeIfNeeded()
            let rep = try XCTUnwrap(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
            try png.write(to: dirURL.appendingPathComponent(filename))
        }
        for width in widths {
            for (name, scheme) in schemes {
                let palette = AgentFlowPalette.resolved(for: scheme)
                let cardView = SwarmPlanSection(
                    projectId: "proj-1",
                    authContextKey: "host-a",
                    canMutate: true,
                    repository: nil,
                    viewModel: vm
                )
                .padding(AgentFlowSpace.u4)
                .frame(width: width)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)
                try saveImage(cardView, width: width, filename: "swarm-plan-card-\(Int(width))-\(name).png")

                let editSheet = SwarmPlanEditSheet(
                    batch: batch,
                    slices: .constant(batch.slices.map(SwarmPlanSliceEdit.init(slice:))),
                    isSaving: false,
                    canMutate: true,
                    errorMessage: "작업 흐름 파일이 바뀌었어요. 흐름을 다시 선택해 주세요.",
                    onClose: {},
                    onSave: {}
                )
                let editView = VStack(spacing: AgentFlowSpace.u3) {
                    NaraHead(
                        title: "병렬 계획 수정",
                        actions: [
                            NaraHeadAction(
                                id: "close",
                                systemImage: "xmark",
                                label: NaraCopy.closeAction,
                                action: {}
                            )
                        ]
                    )
                    editSheet.editorContent(palette: palette)
                        .padding(.horizontal, AgentFlowSpace.u4)
                    Button("수정 저장") {}
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u4)
                }
                .frame(width: width)
                .background(palette.s1)
                .environment(\.colorScheme, scheme)
                try saveHostedImage(editView, width: width, scheme: scheme, filename: "swarm-plan-edit-sheet-\(Int(width))-\(name).png")

                let alertView = NaraAlert(
                    model: SwarmPlanSection.rejectAlertModel(),
                    onPrimary: {},
                    onSecondary: {}
                )
                .padding(AgentFlowSpace.u4)
                .frame(width: width)
                .background(palette.bg)
                .environment(\.colorScheme, scheme)
                try saveImage(alertView, width: width, filename: "swarm-plan-reject-alert-\(Int(width))-\(name).png")
            }
        }
        #endif
    }
}
