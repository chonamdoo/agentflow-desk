import Foundation

public struct SwarmPlanComposition: Equatable, Sendable, Hashable {
    public let selector: String
    public let label: String
    public let disposition: String?
    public let sha256: String

    public init(
        selector: String,
        label: String,
        disposition: String?,
        sha256: String
    ) {
        self.selector = selector
        self.label = label
        self.disposition = disposition
        self.sha256 = sha256
    }

    public var filename: String {
        let trimmed = selector.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        let parts = trimmed.split(whereSeparator: { $0 == "/" || $0 == "\\" })
        return parts.last.map(String.init) ?? trimmed
    }

    public var sha256Prefix: String {
        String(sha256.prefix(12))
    }

    public var dispositionLabelKo: String? {
        guard let raw = disposition?.trimmingCharacters(in: .whitespacesAndNewlines),
              !raw.isEmpty else {
            return nil
        }
        switch raw {
        case "pr": return "PR"
        case "report": return "보고"
        case "managed": return "관리"
        default: return raw
        }
    }
}

public struct SwarmPlanWarning: Equatable, Sendable, Hashable, Identifiable {
    public var id: String { "\(code):\(message)" }
    public let code: String
    public let message: String
    public let unblock: PmWorkTaskUnblockTarget?

    public init(code: String, message: String, unblock: PmWorkTaskUnblockTarget? = nil) {
        self.code = code
        self.message = message
        self.unblock = unblock
    }
}

public struct SwarmPlanSliceBlocked: Equatable, Sendable, Hashable {
    public let code: String
    public let message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }
}

public struct SwarmPlanSlice: Equatable, Sendable, Identifiable {
    public var id: String { "\(sliceId):\(ref)" }
    public let ref: String
    public let sliceId: String
    public let attemptCount: Int
    public let task: String
    public let ownedPaths: [String]
    public let acceptanceCommand: String
    public let provider: String
    public let model: String
    public let effort: String?
    public let composition: SwarmPlanComposition?
    public let state: String
    public let status: String
    public let retryable: Bool
    public let completion: String?
    public let startable: Bool?
    public let blocked: SwarmPlanSliceBlocked?

    public init(
        ref: String,
        sliceId: String,
        attemptCount: Int = 0,
        task: String,
        ownedPaths: [String],
        acceptanceCommand: String,
        provider: String,
        model: String,
        effort: String?,
        composition: SwarmPlanComposition?,
        state: String,
        status: String,
        retryable: Bool,
        completion: String? = nil,
        startable: Bool? = nil,
        blocked: SwarmPlanSliceBlocked? = nil
    ) {
        self.ref = ref
        self.sliceId = sliceId
        self.attemptCount = attemptCount
        self.task = task
        self.ownedPaths = ownedPaths
        self.acceptanceCommand = acceptanceCommand
        self.provider = provider
        self.model = model
        self.effort = effort
        self.composition = composition
        self.state = state
        self.status = status
        self.retryable = retryable
        self.completion = completion
        self.startable = startable
        self.blocked = blocked
    }

    public var effortDisplayLabel: String {
        let trimmed = effort?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? "기본" : trimmed
    }

    private var displayStatus: String {
        let trimmed = status.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? state : trimmed
    }

    public var stateLabelKo: String {
        switch displayStatus {
        case "proposed": return "승인 대기"
        case "running", "active": return "실행 중"
        case "done": return "완료"
        case "merged": return "반영됨"
        case "failed", "partial_failure": return "실패"
        case "withdrawn": return "취소됨"
        case "cancelled": return "중단됨"
        case "unknown": return "확인 필요"
        default: return displayStatus
        }
    }

    public var statusTone: StatusTone {
        switch displayStatus {
        case "proposed": return .needs
        case "running", "active": return .running
        case "done": return .done
        case "merged": return .merged
        case "failed", "partial_failure": return .failed
        case "withdrawn", "cancelled": return .idle
        case "unknown": return .needs
        default: return .idle
        }
    }

    public var isUnknownStatus: Bool {
        displayStatus.lowercased() == "unknown"
    }

    public var isKnownFailedRetryable: Bool {
        let trimmedRef = ref.trimmingCharacters(in: .whitespacesAndNewlines)
        guard retryable, !trimmedRef.isEmpty else { return false }
        let normalized = displayStatus.lowercased()
        return normalized == "failed" || normalized == "withdrawn"
    }

    public var isRetryEligible: Bool {
        let trimmedRef = ref.trimmingCharacters(in: .whitespacesAndNewlines)
        return isKnownFailedRetryable || (retryable && !trimmedRef.isEmpty && isUnknownStatus)
    }
}

public struct SwarmPlanBatch: Equatable, Sendable, Identifiable {
    public var id: String { batchId }
    public let batchId: String
    public let planSha: String
    public let previousPlanSha: String?
    public let state: String
    public let baseOid: String
    public let boardAvailable: Bool?
    public let slices: [SwarmPlanSlice]
    public let warnings: [SwarmPlanWarning]

    public init(
        batchId: String,
        planSha: String,
        previousPlanSha: String? = nil,
        state: String,
        baseOid: String,
        boardAvailable: Bool? = nil,
        slices: [SwarmPlanSlice],
        warnings: [SwarmPlanWarning] = []
    ) {
        self.batchId = batchId
        self.planSha = planSha
        self.previousPlanSha = previousPlanSha
        self.state = state
        self.baseOid = baseOid
        self.boardAvailable = boardAvailable
        self.slices = slices
        self.warnings = warnings
    }

    public var hasCompositions: Bool {
        slices.contains { $0.composition != nil }
    }

    public var isProposed: Bool {
        state == "proposed"
    }

    public var isVisibleInPmChat: Bool {
        switch state {
        case "proposed", "active", "running", "partial_failure", "conflict":
            return true
        default:
            return false
        }
    }

    public var retryableSliceRefs: [String] {
        slices.filter(\.retryable).map(\.ref)
    }

    public var compositionViewKey: String {
        "\(batchId):\(planSha)"
    }

    public var stateLabelKo: String {
        switch state {
        case "proposed": return "승인 대기"
        case "active", "running": return "진행 중"
        case "partial_failure": return "일부 실패"
        case "conflict": return "충돌"
        case "completed": return "완료"
        case "rejected": return "거절됨"
        default: return state
        }
    }

    public var statusTone: StatusTone {
        switch state {
        case "proposed": return .needs
        case "active", "running": return .running
        case "partial_failure", "conflict": return .failed
        case "completed": return .done
        case "rejected": return .idle
        default: return .idle
        }
    }

    public var isTerminalOrProposed: Bool {
        state == "proposed" || state == "rejected" || state == "completed"
    }

    public var hasApprovablePlan: Bool {
        !slices.isEmpty && slices.allSatisfy { slice in
            let trimmed = slice.task.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed.isEmpty { return false }
            let compact = trimmed.filter { !$0.isWhitespace }
            return compact != "{}"
        }
    }

    public var hasUnstartableSlice: Bool {
        slices.contains { $0.startable == false }
    }

    public var unstartableReasonKo: String? {
        for slice in slices where slice.startable == false {
            if let message = slice.blocked?.message.trimmingCharacters(in: .whitespacesAndNewlines), !message.isEmpty {
                return PmWorkTaskTextSanitizer.sanitize(message)
            }
            return "시작할 수 없는 조각이 있어 승인할 수 없어요."
        }
        return nil
    }
}

public enum SwarmPlanWorkTaskBridge {
    public static func matchWorkTask(
        in tasks: [PmWorkTask]?,
        batchId: String,
        slice: SwarmPlanSlice
    ) -> PmWorkTask? {
        guard let tasks, !tasks.isEmpty else { return nil }
        return tasks.first { $0.id == slice.sliceId }
            ?? tasks.first { $0.batchId == batchId && $0.ref == slice.ref }
    }

    public static func isBlockingSwarmRetry(_ task: PmWorkTask?) -> Bool {
        guard let task else { return false }
        return task.status == .done || task.status == .running
    }

    public static func isSliceRetryAllowed(
        slice: SwarmPlanSlice,
        matchedTask: PmWorkTask?,
        hasWorkTaskResume: Bool = true
    ) -> Bool {
        if isBlockingSwarmRetry(matchedTask) {
            return false
        }
        guard !slice.ref.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return false
        }
        if let matchedTask {
            if matchedTask.status == .needsReview {
                return matchedTask.canResume && hasWorkTaskResume
            }
            if matchedTask.canResume && hasWorkTaskResume {
                return true
            }
            return matchedTask.status == .failed && slice.isRetryEligible
        }
        return slice.isRetryEligible
    }

    public static func isEffectiveUnknownSlice(
        slice: SwarmPlanSlice,
        matchedTask: PmWorkTask?
    ) -> Bool {
        if let matchedTask {
            if case .unknown = matchedTask.status {
                return true
            }
            if matchedTask.status == .needsReview
                && matchedTask.reason?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "start_unknown" {
                return true
            }
            return false
        }
        return slice.isUnknownStatus
    }

    public static func effectiveUnknownCount(
        batch: SwarmPlanBatch,
        sharedTasks: [PmWorkTask]?
    ) -> Int {
        batch.slices.count { slice in
            let matched = matchWorkTask(in: sharedTasks, batchId: batch.batchId, slice: slice)
            return isEffectiveUnknownSlice(slice: slice, matchedTask: matched)
        }
    }

    public static func effectiveKnownFailedRetryRefs(
        batch: SwarmPlanBatch,
        sharedTasks: [PmWorkTask]?
    ) -> [String] {
        batch.slices
            .filter { slice in
                let matched = matchWorkTask(in: sharedTasks, batchId: batch.batchId, slice: slice)
                if let matched, matched.status != .failed {
                    return false
                }
                return slice.isKnownFailedRetryable
                    && isSliceRetryAllowed(slice: slice, matchedTask: matched, hasWorkTaskResume: false)
            }
            .map { $0.ref.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    public static func unknownSliceHintKo(canRetry: Bool) -> String {
        if canRetry {
            return "상태를 확인하지 못했습니다. 중복 실행 위험을 확인한 뒤 개별 재시도해 주세요."
        }
        return "상태를 확인하지 못해 자동 재시도를 잠갔습니다."
    }
}

public enum SwarmPlanOptionalEdit: Equatable, Sendable {
    case keep
    case clear
    case set(String)
}

public struct SwarmPlanSliceEdit: Equatable, Sendable, Identifiable {
    public var id: String { ref }
    public let ref: String
    public var task: String
    public var ownedPaths: [String]
    public var acceptanceCommand: String
    public var provider: String
    public var model: String
    public var effort: SwarmPlanOptionalEdit
    public var composition: SwarmPlanOptionalEdit
    public var completion: String?

    public init(
        ref: String,
        task: String,
        ownedPaths: [String],
        acceptanceCommand: String,
        provider: String,
        model: String,
        effort: SwarmPlanOptionalEdit = .keep,
        composition: SwarmPlanOptionalEdit = .keep,
        completion: String? = nil
    ) {
        self.ref = ref
        self.task = task
        self.ownedPaths = ownedPaths
        self.acceptanceCommand = acceptanceCommand
        self.provider = provider
        self.model = model
        self.effort = effort
        self.composition = composition
        self.completion = completion
    }

    public init(slice: SwarmPlanSlice) {
        self.init(
            ref: slice.ref,
            task: slice.task,
            ownedPaths: slice.ownedPaths,
            acceptanceCommand: slice.acceptanceCommand,
            provider: slice.provider,
            model: slice.model,
            effort: .keep,
            composition: .keep,
            completion: slice.completion
        )
    }
}

public struct SwarmPlanDispatchError: Equatable, Sendable {
    public let code: String
    public let message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }
}

public struct SwarmPlanSliceOutcome: Equatable, Sendable {
    public let sliceId: String
    public let state: String
    public let afRunId: String?

    public init(sliceId: String, state: String, afRunId: String?) {
        self.sliceId = sliceId
        self.state = state
        self.afRunId = afRunId
    }
}

public struct SwarmPlanDecisionResult: Equatable, Sendable {
    public let slices: [SwarmPlanSliceOutcome]
    public let dispatchError: SwarmPlanDispatchError?

    public init(
        slices: [SwarmPlanSliceOutcome],
        dispatchError: SwarmPlanDispatchError? = nil
    ) {
        self.slices = slices
        self.dispatchError = dispatchError
    }
}

public struct SwarmPlanRetryResult: Equatable, Sendable {
    public let slices: [SwarmPlanSliceOutcome]
    public let retried: [SwarmPlanSliceOutcome]
    public let preserved: [SwarmPlanSliceOutcome]
    public let unknown: [SwarmPlanSliceOutcome]
    public let excludedCancelled: [SwarmPlanSliceOutcome]
    public let dispatchError: SwarmPlanDispatchError?

    public init(
        slices: [SwarmPlanSliceOutcome],
        retried: [SwarmPlanSliceOutcome],
        preserved: [SwarmPlanSliceOutcome],
        unknown: [SwarmPlanSliceOutcome],
        excludedCancelled: [SwarmPlanSliceOutcome],
        dispatchError: SwarmPlanDispatchError? = nil
    ) {
        self.slices = slices
        self.retried = retried
        self.preserved = preserved
        self.unknown = unknown
        self.excludedCancelled = excludedCancelled
        self.dispatchError = dispatchError
    }
}

public enum SwarmPlanErrorCopy {
    public static let refreshTriggerCodes: Set<String> = [
        "composition_changed",
        "composition_not_shown",
        "plan_sha_mismatch",
        "plan_already_consumed",
    ]

    public static func shouldReloadAfterError(code: String?) -> Bool {
        guard let code else { return false }
        return refreshTriggerCodes.contains(code)
    }

    public static func conflictMessageKo(code: String?, reloaded: Bool) -> String {
        switch code {
        case "composition_changed":
            return reloaded
                ? "작업 흐름 파일이 바뀌었어요. 최신 계획을 다시 불러왔어요. 흐름을 다시 선택하거나 파일을 되돌린 뒤 승인해 주세요."
                : "작업 흐름 파일이 바뀌었어요. 최신 계획을 불러오지 못했어요. 다시 불러온 뒤 흐름을 다시 선택하거나 파일을 되돌려 승인해 주세요."
        case "composition_not_shown":
            return reloaded
                ? "작업 흐름 정보를 먼저 확인해야 승인할 수 있어요. 최신 계획을 다시 불러왔어요."
                : "작업 흐름 정보를 먼저 확인해야 승인할 수 있어요. 최신 계획을 불러오지 못했으니 다시 확인해 주세요."
        case "plan_sha_mismatch":
            return reloaded
                ? "계획이 이미 수정되었어요. 최신 계획을 다시 불러왔으니 확인 후 진행해 주세요."
                : "계획이 이미 수정되었어요. 최신 계획을 불러오지 못했으니 다시 확인해 주세요."
        case "plan_already_consumed":
            return reloaded
                ? "이미 처리된 계획이에요. 최신 상태를 다시 불러왔어요."
                : "이미 처리된 계획이에요. 최신 상태를 불러오지 못했으니 다시 확인해 주세요."
        default:
            return messageKo(code: code)
        }
    }

    public static func messageKo(code: String?, fallback: String? = nil) -> String {
        switch code {
        case "composition_changed":
            return conflictMessageKo(code: code, reloaded: true)
        case "composition_not_shown":
            return conflictMessageKo(code: code, reloaded: true)
        case "plan_sha_mismatch":
            return conflictMessageKo(code: code, reloaded: true)
        case "plan_already_consumed":
            return conflictMessageKo(code: code, reloaded: true)
        case "forbidden", "mobile_readonly", "readonly_forbidden":
            return "읽기 전용 연결이라 계획을 바꿀 수 없어요."
        case "owner_required":
            return "소유자 권한이 있어야 계획을 승인·수정·재시도할 수 있어요."
        case "project_not_found":
            return "이 연결에서 볼 수 없는 프로젝트예요."
        case "plan_not_found":
            return "계획을 찾을 수 없어요. 목록을 다시 확인해 주세요."
        case "estop_active":
            return "비상 정지 중이라 계획을 승인·수정·재시도할 수 없어요."
        case "protected_path":
            return "보호된 경로가 포함되어 있어 처리할 수 없어요."
        case "composition_not_found":
            return "지정한 작업 흐름 파일을 찾을 수 없어요."
        case "composition_invalid":
            return "작업 흐름 파일 형식이 올바르지 않아요."
        case "composition_needs_managed":
            return "이 작업 흐름은 관리 모드에서만 쓸 수 있어요."
        case "unsupported_af_coding_provider":
            return "지원하지 않는 실행 도구예요. 다른 도구를 골라 주세요."
        case "invalid_slice_ref":
            return "다시 시도할 조각이 올바르지 않아요."
        case "invalid_request", "invalid_params":
            return "입력 내용을 확인해 주세요."
        case "af_board_unavailable":
            return "작업판에 연결할 수 없어요. 잠시 뒤 다시 시도해 주세요."
        case "boot_hold_active", "global_hold_active":
            return "일시 정지 중이라 지금은 처리할 수 없어요."
        case "safe_read_only":
            return "안전 읽기 전용 모드라 변경할 수 없어요."
        case "capability_unavailable":
            return "현재 서버에서 지원하지 않는 기능이에요."
        case "scope_measurement_degraded":
            return "변경 범위 확인이 불안정해 지금은 수정할 수 없어요."
        default:
            return UserFacingCopy.refusalMessageKo(
                code: code ?? "unknown",
                fallback: fallback ?? "요청을 처리하지 못했어요."
            )
        }
    }

    public static func messageKo(error: Error) -> String {
        if let domain = error as? DomainError {
            switch domain {
            case .serverRefused(let code, let message):
                return messageKo(code: code, fallback: message)
            default:
                return domain.userFacingMessageKo
            }
        }
        return UserFacingCopy.sanitizeRawMessageKo(error.localizedDescription)
    }

    public static func errorCode(from error: Error) -> String? {
        if case let DomainError.serverRefused(code, _) = error {
            return code
        }
        return nil
    }
}

public protocol SwarmBatchRepository: Sendable {
    func listBatches(projectId: String, state: String, limit: Int) async throws -> [SwarmPlanBatch]
    func inspectBatch(projectId: String, batchId: String) async throws -> SwarmPlanBatch
    func approveBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        compositionsShown: Bool
    ) async throws -> SwarmPlanDecisionResult
    func rejectBatch(
        projectId: String,
        batchId: String,
        planSha: String
    ) async throws -> SwarmPlanDecisionResult
    func reviseBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        baseOid: String?,
        slices: [SwarmPlanSliceEdit]
    ) async throws -> SwarmPlanBatch
    func retryBatch(
        projectId: String,
        batchId: String,
        planSha: String,
        sliceRefs: [String]?
    ) async throws -> SwarmPlanRetryResult
}
