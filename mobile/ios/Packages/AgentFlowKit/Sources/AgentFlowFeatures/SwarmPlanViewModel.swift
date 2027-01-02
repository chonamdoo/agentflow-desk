import AgentFlowDomain
import Foundation
import Observation

@MainActor
@Observable
public final class SwarmPlanViewModel {
    public private(set) var batches: [SwarmPlanBatch] = []
    public private(set) var isLoading: Bool = false
    public private(set) var inFlightBatchId: String?
    public private(set) var loadError: String?
    public private(set) var loadErrorCode: String?
    public private(set) var actionError: String?
    public private(set) var lastActionErrorCode: String?
    public private(set) var actionNotice: String?
    public private(set) var shownCompositionKeys: Set<String> = []
    public private(set) var reloadCountForConflict: Int = 0

    private var activeProjectId: String?
    private var activeAuthContextKey: String?
    private var loadGeneration: UInt64 = 0

    public init() {}

    public nonisolated static func canMutate(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isOffline: Bool,
        isArchived: Bool = false
    ) -> Bool {
        guard scope == .standard, !estopActive, !isOffline, !isArchived else { return false }
        if hostMode == .quarantine || hostMode == .adopting {
            return false
        }
        return true
    }

    public nonisolated static func blockedReasonKo(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isOffline: Bool,
        isArchived: Bool = false
    ) -> String? {
        if isOffline {
            return "오프라인 상태에서는 계획을 변경할 수 없어요."
        }
        if isArchived {
            return "보관된 대화에서는 계획을 변경하거나 재시도할 수 없어요."
        }
        if hostMode == .quarantine || hostMode == .adopting {
            return "호스트 점검 중에는 계획을 변경할 수 없어요."
        }
        if scope != .standard {
            return "보기만 권한(mobile:readonly)에서는 계획 조회만 가능해요."
        }
        if estopActive {
            return "전체 정지 중이라 계획을 변경할 수 없어요."
        }
        return nil
    }

    public func markCompositionsShown(for batch: SwarmPlanBatch) {
        guard batch.hasCompositions else { return }
        shownCompositionKeys.insert(batch.compositionViewKey)
    }

    public func hasShownCompositions(for batch: SwarmPlanBatch) -> Bool {
        batch.hasCompositions && shownCompositionKeys.contains(batch.compositionViewKey)
    }

    public func clearActionFeedback() {
        actionError = nil
        lastActionErrorCode = nil
        actionNotice = nil
    }

    public func load(
        projectId: String?,
        authContextKey: String?,
        repository: (any SwarmBatchRepository)?
    ) async {
        let resolvedAuth = authContextKey ?? "offline"
        loadGeneration &+= 1
        let gen = loadGeneration
        let switched = activeProjectId != projectId || activeAuthContextKey != resolvedAuth
        activeProjectId = projectId
        activeAuthContextKey = resolvedAuth
        if switched {
            batches = []
            shownCompositionKeys = []
            actionError = nil
            lastActionErrorCode = nil
            actionNotice = nil
            inFlightBatchId = nil
        }
        loadError = nil
        loadErrorCode = nil

        guard let projectId, !projectId.isEmpty, let repository else {
            isLoading = false
            return
        }

        isLoading = true
        defer {
            if loadGeneration == gen {
                isLoading = false
            }
        }
        do {
            async let proposedTask = repository.listBatches(projectId: projectId, state: "proposed", limit: 100)
            async let recentTask = repository.listBatches(projectId: projectId, state: "all", limit: 20)
            let (proposed, recent) = try await (proposedTask, recentTask)
            guard loadGeneration == gen,
                  activeProjectId == projectId,
                  activeAuthContextKey == resolvedAuth else {
                return
            }
            var seenIds = Set<String>()
            var merged: [SwarmPlanBatch] = []
            for batch in proposed + recent where batch.isVisibleInPmChat {
                if seenIds.insert(batch.batchId).inserted {
                    merged.append(batch)
                }
            }
            batches = merged
        } catch {
            guard loadGeneration == gen,
                  activeProjectId == projectId,
                  activeAuthContextKey == resolvedAuth else {
                return
            }
            loadErrorCode = SwarmPlanErrorCopy.errorCode(from: error)
            loadError = SwarmPlanErrorCopy.messageKo(error: error)
        }
    }

    @discardableResult
    public func approve(
        batch: SwarmPlanBatch,
        projectId: String,
        authContextKey: String?,
        repository: (any SwarmBatchRepository)?,
        canMutate: Bool,
        onMutated: (() -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            actionError = SwarmPlanErrorCopy.messageKo(code: "forbidden")
            return false
        }
        guard batch.hasApprovablePlan else {
            actionError = "계획 내용이 비어 있어 승인할 수 없어요."
            return false
        }
        if batch.hasUnstartableSlice {
            actionError = batch.unstartableReasonKo ?? "시작할 수 없는 조각이 있어 승인할 수 없어요."
            return false
        }
        guard inFlightBatchId == nil, let repository else { return false }
        let compositionsShown = hasShownCompositions(for: batch)
        return await performMutation(
            batchId: batch.batchId,
            projectId: projectId,
            authContextKey: authContextKey,
            repository: repository,
            onMutated: onMutated,
            successNotice: { (result: SwarmPlanDecisionResult) in
                if let dispatch = result.dispatchError {
                    return "계획을 승인했지만 실행 시작에 문제가 생겼어요: \(SwarmPlanErrorCopy.messageKo(code: dispatch.code, fallback: dispatch.message))"
                }
                return "병렬 계획을 승인했어요."
            },
            action: {
                try await repository.approveBatch(
                    projectId: projectId,
                    batchId: batch.batchId,
                    planSha: batch.planSha,
                    compositionsShown: compositionsShown
                )
            }
        )
    }

    @discardableResult
    public func reject(
        batch: SwarmPlanBatch,
        projectId: String,
        authContextKey: String?,
        repository: (any SwarmBatchRepository)?,
        canMutate: Bool,
        onMutated: (() -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            actionError = SwarmPlanErrorCopy.messageKo(code: "forbidden")
            return false
        }
        guard inFlightBatchId == nil, let repository else { return false }
        return await performMutation(
            batchId: batch.batchId,
            projectId: projectId,
            authContextKey: authContextKey,
            repository: repository,
            onMutated: onMutated,
            successNotice: { (_: SwarmPlanDecisionResult) in
                "병렬 계획을 거절했어요."
            },
            action: {
                try await repository.rejectBatch(
                    projectId: projectId,
                    batchId: batch.batchId,
                    planSha: batch.planSha
                )
            }
        )
    }

    @discardableResult
    public func revise(
        batch: SwarmPlanBatch,
        edits: [SwarmPlanSliceEdit],
        projectId: String,
        authContextKey: String?,
        repository: (any SwarmBatchRepository)?,
        canMutate: Bool,
        onMutated: (() -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            actionError = SwarmPlanErrorCopy.messageKo(code: "forbidden")
            return false
        }
        guard inFlightBatchId == nil, let repository else { return false }
        let baseOid = batch.baseOid.trimmingCharacters(in: .whitespacesAndNewlines)
        return await performMutation(
            batchId: batch.batchId,
            projectId: projectId,
            authContextKey: authContextKey,
            repository: repository,
            onMutated: onMutated,
            successNotice: { (_: SwarmPlanBatch) in
                "계획을 수정했어요. 바뀐 내용을 확인한 뒤 승인해 주세요."
            },
            action: {
                try await repository.reviseBatch(
                    projectId: projectId,
                    batchId: batch.batchId,
                    planSha: batch.planSha,
                    baseOid: baseOid.isEmpty ? nil : baseOid,
                    slices: edits
                )
            }
        )
    }

    @discardableResult
    public func retry(
        batch: SwarmPlanBatch,
        sliceRefs: [String]?,
        projectId: String,
        authContextKey: String?,
        repository: (any SwarmBatchRepository)?,
        canMutate: Bool,
        sharedTasks: [PmWorkTask]? = nil,
        onMutated: (() -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            actionError = SwarmPlanErrorCopy.messageKo(code: "forbidden")
            return false
        }
        guard inFlightBatchId == nil, let repository else { return false }
        let liveBatch = batches.first { $0.batchId == batch.batchId } ?? batch
        if liveBatch.planSha != batch.planSha {
            actionError = "계획 버전이 바뀌어 재시도할 수 없어요. 최신 상태를 확인해 주세요."
            return false
        }
        let allowedRefs = Set(
            liveBatch.slices.compactMap { slice -> String? in
                let matched = SwarmPlanWorkTaskBridge.matchWorkTask(
                    in: sharedTasks,
                    batchId: liveBatch.batchId,
                    slice: slice
                )
                guard SwarmPlanWorkTaskBridge.isSliceRetryAllowed(
                    slice: slice,
                    matchedTask: matched,
                    hasWorkTaskResume: false
                ) else {
                    return nil
                }
                let trimmed = slice.ref.trimmingCharacters(in: .whitespacesAndNewlines)
                return trimmed.isEmpty ? nil : trimmed
            }
        )
        let resolvedRefs: [String] = sliceRefs?
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
            ?? SwarmPlanWorkTaskBridge.effectiveKnownFailedRetryRefs(batch: liveBatch, sharedTasks: sharedTasks)
        guard !liveBatch.isTerminalOrProposed,
              !resolvedRefs.isEmpty,
              resolvedRefs.allSatisfy({ allowedRefs.contains($0) }) else {
            actionError = "다시 시도할 수 있는 상태의 작업만 재시도할 수 있어요."
            return false
        }
        return await performMutation(
            batchId: batch.batchId,
            projectId: projectId,
            authContextKey: authContextKey,
            repository: repository,
            onMutated: onMutated,
            successNotice: { (result: SwarmPlanRetryResult) in
                if let dispatch = result.dispatchError {
                    return "다시 시도를 요청했지만 실행 시작에 문제가 생겼어요: \(SwarmPlanErrorCopy.messageKo(code: dispatch.code, fallback: dispatch.message))"
                }
                return "실패한 조각 \(result.retried.count)건을 다시 시도했어요."
            },
            action: {
                try await repository.retryBatch(
                    projectId: projectId,
                    batchId: batch.batchId,
                    planSha: batch.planSha,
                    sliceRefs: resolvedRefs
                )
            }
        )
    }

    private func performMutation<Result: Sendable>(
        batchId: String,
        projectId: String,
        authContextKey: String?,
        repository: any SwarmBatchRepository,
        onMutated: (() -> Void)? = nil,
        successNotice: (Result) -> String,
        action: () async throws -> Result
    ) async -> Bool {
        guard !isLoading, loadError == nil else {
            return false
        }
        let resolvedAuth = authContextKey ?? "offline"
        inFlightBatchId = batchId
        actionError = nil
        lastActionErrorCode = nil
        actionNotice = nil
        defer {
            if inFlightBatchId == batchId {
                inFlightBatchId = nil
            }
        }
        do {
            let result = try await action()
            guard activeProjectId == projectId, activeAuthContextKey == resolvedAuth else {
                return false
            }
            actionNotice = successNotice(result)
            await load(projectId: projectId, authContextKey: authContextKey, repository: repository)
            onMutated?()
            return true
        } catch {
            guard activeProjectId == projectId, activeAuthContextKey == resolvedAuth else {
                return false
            }
            let code = SwarmPlanErrorCopy.errorCode(from: error)
            lastActionErrorCode = code
            if SwarmPlanErrorCopy.shouldReloadAfterError(code: code) {
                reloadCountForConflict += 1
                await load(projectId: projectId, authContextKey: authContextKey, repository: repository)
                guard activeProjectId == projectId, activeAuthContextKey == resolvedAuth else {
                    return false
                }
                actionError = SwarmPlanErrorCopy.conflictMessageKo(code: code, reloaded: loadError == nil)
            } else {
                actionError = SwarmPlanErrorCopy.messageKo(error: error)
            }
            return false
        }
    }
}
