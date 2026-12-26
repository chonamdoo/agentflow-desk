import Foundation

public enum SessionTodoBudgets {
    public static let maxEntries = 256
    public static let maxTextChars = 280
    public static let maxEntryIdChars = 128
    public static let compactionSummaryMaxBytes = 512
    public static let stallReminderMaxBytes = 256
    public static let maxStallRemindersPerTurn = 1
    public static let workItemsMaxRows = 200
}

public enum TodoNativeAvailability: String, Codable, Sendable, Equatable, Hashable {
    case available
    case unavailable
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        self = TodoNativeAvailability(rawOptional: raw)
    }

    public init(rawOptional: String?) {
        let cleaned = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoNativeAvailability(rawValue: cleaned) ?? .unknown
    }
}

public enum TodoCaptureKind: String, Codable, Sendable, Equatable, Hashable {
    case snapshot
    case delta
    case none

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        self = TodoCaptureKind(rawOptional: raw)
    }

    public init(rawOptional: String?) {
        let cleaned = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoCaptureKind(rawValue: cleaned) ?? .none
    }
}

public enum TodoTrackingMode: String, Codable, Sendable, Equatable, Hashable {
    case nativeStructuredPlanTool = "native_structured_plan_tool"
    case fallbackMcpTodoTool = "fallback_mcp_todo_tool"
    case observeOnly = "observe_only"
    case disabled = "disabled"
}

public enum TodoTrackingReason: String, Codable, Sendable, Equatable, Hashable {
    case nativeStructuredAvailable = "native_structured_available"
    case unobservableNativeTool = "unobservable_native_tool"
    case fallbackMcpSelected = "fallback_mcp_selected"
    case hostHarnessDisabled = "host_harness_disabled"
    case mcpUnavailable = "mcp_unavailable"
    case unknownCapabilityFailClosed = "unknown_capability_fail_closed"
    case permissionDenied = "permission_denied"
    case workTaskScopeClosed = "work_task_scope_closed"
}

public enum TodoSessionScope: String, Codable, Sendable, Equatable, Hashable {
    case standard = "standard"
    case workTaskClosed = "work_task_closed"
    case readOnlyExplorer = "read_only_explorer"
    case noTools = "no_tools"
    case unattendedReject = "unattended_reject"
    case archivedOrDeleted = "archived_or_deleted"
    case mobileReadonly = "mobile_readonly"
    case unknown = "unknown"

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoSessionScope(rawValue: cleaned) ?? .unknown
    }
}

public enum TodoPlanSource: String, Codable, Sendable, Equatable, Hashable {
    case nativeTool = "native_tool"
    case fallbackMcp = "fallback_mcp"
    case observedProvisional = "observed_provisional"
    case unknown = "unknown"

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoPlanSource(rawValue: cleaned) ?? .unknown
    }
}

public enum TodoPlanSemantics: String, Codable, Sendable, Equatable, Hashable {
    case replaceComplete = "replace_complete"
    case patch = "patch"
    case split = "split"
    case clear = "clear"
    case unknown = "unknown"

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        let cleaned = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = TodoPlanSemantics(rawValue: cleaned) ?? .unknown
    }
}

public enum TodoPlanValidationError: String, Error, Sendable, Equatable, Hashable {
    case incompleteReplaceForbidden = "incomplete_replace_forbidden"
    case unconfirmedWrite = "unconfirmed_write"
    case missingEntryId = "missing_entry_id"
    case splitRequiresMultipleChildren = "split_requires_multiple_children"
    case splitMissingSupersedesId = "split_missing_supersedes_id"
    case clearMustBeEmpty = "clear_must_be_empty"
    case duplicateEntryId = "duplicate_entry_id"
    case unknownField = "unknown_field"
    case textTooLong = "text_too_long"
    case entryIdTooLong = "entry_id_too_long"
    case tooManyEntries = "too_many_entries"
    case invalidPayload = "invalid_payload"
    case readMustBeEmpty = "read_must_be_empty"
    case entriesNotAllowedForOp = "entries_not_allowed_for_op"
}

public enum WorkItemEditor: String, Codable, Sendable, Equatable, Hashable {
    case human
    case agent
    case system
    case unknown

    public init(from decoder: Decoder) throws {
        let raw = try? decoder.singleValueContainer().decode(String.self)
        self = WorkItemEditor(rawOptional: raw)
    }

    public init(rawOptional: String?) {
        let cleaned = rawOptional?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        self = WorkItemEditor(rawValue: cleaned) ?? .unknown
    }

    public var labelKo: String {
        switch self {
        case .human:
            return "사람 편집"
        case .agent:
            return "AI 편집"
        case .system:
            return "시스템"
        case .unknown:
            return "미확인 편집자"
        }
    }
}

public enum WorkItemConflictCode: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case revisionConflict = "work_item_revision_conflict"
    case humanProtected = "work_item_human_protected"
    case terminalLocked = "work_item_terminal_locked"
    case idempotencyMismatch = "work_item_idempotency_mismatch"
    case dependencyIncomplete = "work_item_dependency_incomplete"
    case limitExceeded = "work_item_limit_exceeded"

    public var messageKo: String {
        switch self {
        case .revisionConflict:
            return "다른 기기나 턴에서 항목이 이미 변경되었습니다(구버전 충돌). 최신 목록을 다시 불러왔습니다."
        case .humanProtected:
            return "사람이 만들거나 고정한 항목은 AI가 덮어쓸 수 없습니다."
        case .terminalLocked:
            return "이미 끝난 항목이거나 사람이 직접 확인해야 하는 상태입니다."
        case .idempotencyMismatch:
            return "같은 요청 식별자로 다른 내용이 전달되어 거절되었습니다."
        case .dependencyIncomplete:
            return "먼저 끝내야 하는 작업 항목이 아직 완료되지 않았습니다."
        case .limitExceeded:
            return "세션 체크리스트 최대 개수(200개)를 초과했습니다."
        }
    }
}

public struct TodoTrackingCapability: Codable, Sendable, Equatable, Hashable {
    public let nativeAvailability: TodoNativeAvailability
    public let captureKind: TodoCaptureKind
    public let canDisableNative: Bool
    public let scopedMcp: Bool

    public init(
        nativeAvailability: TodoNativeAvailability = .unknown,
        captureKind: TodoCaptureKind = .none,
        canDisableNative: Bool = false,
        scopedMcp: Bool = false
    ) {
        self.nativeAvailability = nativeAvailability
        self.captureKind = captureKind
        self.canDisableNative = canDisableNative
        self.scopedMcp = scopedMcp
    }

    private enum CodingKeys: String, CodingKey {
        case nativeAvailability
        case captureKind
        case canDisableNative
        case scopedMcp
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.nativeAvailability = (try? container.decodeIfPresent(TodoNativeAvailability.self, forKey: .nativeAvailability)) ?? .unknown
        self.captureKind = (try? container.decodeIfPresent(TodoCaptureKind.self, forKey: .captureKind)) ?? .none
        self.canDisableNative = (try? container.decodeIfPresent(Bool.self, forKey: .canDisableNative)) ?? false
        self.scopedMcp = (try? container.decodeIfPresent(Bool.self, forKey: .scopedMcp)) ?? false
    }
}

public struct TodoTrackingContext: Codable, Sendable, Equatable, Hashable {
    public let permissionAllowsMutation: Bool
    public let hostHarnessDisabled: Bool
    public let nativeConfirmedDisabled: Bool
    public let workTaskTodoExplicitlyOpened: Bool
    public let sessionScope: TodoSessionScope

    public init(
        permissionAllowsMutation: Bool,
        hostHarnessDisabled: Bool = false,
        nativeConfirmedDisabled: Bool = false,
        workTaskTodoExplicitlyOpened: Bool = false,
        sessionScope: TodoSessionScope = .standard
    ) {
        self.permissionAllowsMutation = permissionAllowsMutation
        self.hostHarnessDisabled = hostHarnessDisabled
        self.nativeConfirmedDisabled = nativeConfirmedDisabled
        self.workTaskTodoExplicitlyOpened = workTaskTodoExplicitlyOpened
        self.sessionScope = sessionScope
    }
}

public struct TodoTrackingDecision: Codable, Sendable, Equatable, Hashable {
    public let mode: TodoTrackingMode
    public let reason: TodoTrackingReason
    public let exposeFallbackMcp: Bool
    public let rejectDirectFallbackCall: Bool
    public let preservesExistingScopeTools: Bool
    public let allowsReadUpdates: Bool

    public init(
        mode: TodoTrackingMode,
        reason: TodoTrackingReason,
        exposeFallbackMcp: Bool,
        rejectDirectFallbackCall: Bool,
        preservesExistingScopeTools: Bool,
        allowsReadUpdates: Bool
    ) {
        self.mode = mode
        self.reason = reason
        self.exposeFallbackMcp = exposeFallbackMcp
        self.rejectDirectFallbackCall = rejectDirectFallbackCall
        self.preservesExistingScopeTools = preservesExistingScopeTools
        self.allowsReadUpdates = allowsReadUpdates
    }
}

public enum TodoTrackingPolicy {
    public static func resolve(
        capability: TodoTrackingCapability,
        context: TodoTrackingContext
    ) -> TodoTrackingDecision {
        switch context.sessionScope {
        case .noTools, .unattendedReject, .archivedOrDeleted:
            return TodoTrackingDecision(
                mode: .disabled,
                reason: .permissionDenied,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: false,
                allowsReadUpdates: false
            )
        case .mobileReadonly:
            return TodoTrackingDecision(
                mode: .disabled,
                reason: .permissionDenied,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: false,
                allowsReadUpdates: true
            )
        case .readOnlyExplorer:
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .permissionDenied,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        case .workTaskClosed where !context.workTaskTodoExplicitlyOpened:
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .workTaskScopeClosed,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        case .standard, .workTaskClosed, .unknown:
            break
        }

        if !context.permissionAllowsMutation {
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .permissionDenied,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        if capability.nativeAvailability == .available && capability.captureKind != .none {
            return TodoTrackingDecision(
                mode: .nativeStructuredPlanTool,
                reason: .nativeStructuredAvailable,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        if capability.nativeAvailability == .unknown {
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .unknownCapabilityFailClosed,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        let nativeAbsentOrDisabled = capability.nativeAvailability == .unavailable
            || (capability.canDisableNative && context.nativeConfirmedDisabled)

        if !nativeAbsentOrDisabled {
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .unobservableNativeTool,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        if context.hostHarnessDisabled {
            return TodoTrackingDecision(
                mode: .observeOnly,
                reason: .hostHarnessDisabled,
                exposeFallbackMcp: false,
                rejectDirectFallbackCall: true,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        if capability.scopedMcp {
            return TodoTrackingDecision(
                mode: .fallbackMcpTodoTool,
                reason: .fallbackMcpSelected,
                exposeFallbackMcp: true,
                rejectDirectFallbackCall: false,
                preservesExistingScopeTools: true,
                allowsReadUpdates: true
            )
        }

        return TodoTrackingDecision(
            mode: .observeOnly,
            reason: .mcpUnavailable,
            exposeFallbackMcp: false,
            rejectDirectFallbackCall: true,
            preservesExistingScopeTools: true,
            allowsReadUpdates: true
        )
    }
}

public struct ActiveTodoPlanEntry: Identifiable, Codable, Sendable, Equatable, Hashable {
    public let entryId: String
    public let nativeId: String?
    public let position: Int
    public let entryRevision: Int
    public let text: String
    public let status: SessionReportedTodoStatus
    public let source: TodoPlanSource
    public let supersedesId: String?

    public var id: String { entryId }

    public init(
        entryId: String,
        nativeId: String? = nil,
        position: Int,
        entryRevision: Int = 1,
        text: String,
        status: SessionReportedTodoStatus,
        source: TodoPlanSource = .unknown,
        supersedesId: String? = nil
    ) {
        self.entryId = entryId
        self.nativeId = nativeId
        self.position = position
        self.entryRevision = entryRevision
        self.text = text
        self.status = status
        self.source = source
        self.supersedesId = supersedesId
    }

    private enum CodingKeys: String, CodingKey {
        case entryId
        case nativeId
        case position
        case entryRevision
        case text
        case status
        case source
        case supersedesId
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.entryId = try container.decode(String.self, forKey: .entryId)
        self.nativeId = try container.decodeIfPresent(String.self, forKey: .nativeId)
        self.position = try container.decode(Int.self, forKey: .position)
        self.entryRevision = try container.decodeIfPresent(Int.self, forKey: .entryRevision) ?? 1
        self.text = try container.decode(String.self, forKey: .text)
        let rawStatus = try container.decodeIfPresent(String.self, forKey: .status)
        self.status = SessionReportedTodoStatus(rawOptional: rawStatus)
        self.source = try container.decodeIfPresent(TodoPlanSource.self, forKey: .source) ?? .unknown
        self.supersedesId = try container.decodeIfPresent(String.self, forKey: .supersedesId)
    }
}

public struct ActiveTodoPlan: Codable, Sendable, Equatable, Hashable {
    public let planId: String
    public let rootThreadId: String
    public let generation: Int
    public let planRevision: Int
    public let active: Bool
    public let source: TodoPlanSource
    public let turnId: String
    public let lastSeq: Int64
    public let entries: [ActiveTodoPlanEntry]

    public var isExplicitlyCleared: Bool {
        !active && entries.isEmpty
    }

    public var completedCount: Int {
        entries.filter { $0.status == .completed }.count
    }

    public var totalCount: Int {
        entries.count
    }

    public init(
        planId: String,
        rootThreadId: String,
        generation: Int,
        planRevision: Int,
        active: Bool,
        source: TodoPlanSource,
        turnId: String,
        lastSeq: Int64,
        entries: [ActiveTodoPlanEntry]
    ) {
        self.planId = planId
        self.rootThreadId = rootThreadId
        self.generation = generation
        self.planRevision = planRevision
        self.active = active
        self.source = source
        self.turnId = turnId
        self.lastSeq = lastSeq
        self.entries = entries
    }
}

public enum ActiveTodoPlanState: Sendable, Equatable {
    case neverEmitted
    case cleared(ActiveTodoPlan)
    case active(ActiveTodoPlan)

    public init(_ plan: ActiveTodoPlan?) {
        guard let plan else {
            self = .neverEmitted
            return
        }
        if plan.entries.isEmpty {
            self = .cleared(plan)
        } else {
            self = .active(plan)
        }
    }
}

public struct TodoPlanChangeEntryPayload: Sendable, Equatable {
    public let entryId: String?
    public let text: String
    public let status: SessionReportedTodoStatus
    public let supersedesId: String?

    public init(entryId: String?, text: String, status: SessionReportedTodoStatus, supersedesId: String?) {
        self.entryId = entryId
        self.text = text
        self.status = status
        self.supersedesId = supersedesId
    }
}

public enum TodoPlanChangeValidator {
    private static let allowedEnvelopeKeys: Set<String> = [
        "sessionId",
        "rootThreadId",
        "turnId",
        "attemptId",
        "generation",
        "planId",
        "source",
        "sourceCursor",
        "operationId",
        "baseRevision",
        "semantics",
        "entries",
        "remove",
        "completeInput",
        "confirmed",
        "correlationId"
    ]

    private static let allowedFallbackRequestKeys: Set<String> = [
        "op",
        "operationId",
        "baseRevision",
        "entries",
        "remove",
        "completeInput"
    ]

    public static func validateEnvelope(jsonObject obj: [String: Any]) -> Result<Void, TodoPlanValidationError> {
        for key in obj.keys where !allowedEnvelopeKeys.contains(key) {
            return .failure(.unknownField)
        }
        guard let confirmed = obj["confirmed"] as? Bool else {
            return .failure(.invalidPayload)
        }
        if !confirmed {
            return .failure(.unconfirmedWrite)
        }
        guard let semanticsRaw = obj["semantics"] as? String else {
            return .failure(.invalidPayload)
        }
        let semantics = TodoPlanSemantics(rawValue: semanticsRaw) ?? .unknown
        let completeInput = obj["completeInput"] as? Bool ?? false
        let entries = obj["entries"] as? [[String: Any]] ?? []
        let remove = obj["remove"] as? [String] ?? []
        return validateMutation(
            semantics: semantics,
            entries: entries,
            remove: remove,
            completeInput: completeInput,
            requireIdsForPatch: true
        )
    }

    public static func validateFallbackMcpRequest(jsonObject obj: [String: Any]) -> Result<Void, TodoPlanValidationError> {
        for key in obj.keys where !allowedFallbackRequestKeys.contains(key) {
            return .failure(.unknownField)
        }
        guard let op = (obj["op"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() else {
            return .failure(.invalidPayload)
        }
        let entries = obj["entries"] as? [[String: Any]] ?? []
        let remove = obj["remove"] as? [String] ?? []
        let completeInput = obj["completeInput"] as? Bool ?? false
        switch op {
        case "read":
            if !entries.isEmpty || !remove.isEmpty {
                return .failure(.readMustBeEmpty)
            }
            return .success(())
        case "remove":
            if !entries.isEmpty {
                return .failure(.entriesNotAllowedForOp)
            }
            return .success(())
        case "replace":
            return validateMutation(semantics: .replaceComplete, entries: entries, remove: remove, completeInput: completeInput, requireIdsForPatch: false)
        case "patch":
            return validateMutation(semantics: .patch, entries: entries, remove: remove, completeInput: completeInput, requireIdsForPatch: true)
        case "split":
            return validateMutation(semantics: .split, entries: entries, remove: remove, completeInput: completeInput, requireIdsForPatch: true)
        case "clear":
            return validateMutation(semantics: .clear, entries: entries, remove: remove, completeInput: completeInput, requireIdsForPatch: false)
        default:
            return .failure(.invalidPayload)
        }
    }

    private static func validateMutation(
        semantics: TodoPlanSemantics,
        entries: [[String: Any]],
        remove: [String],
        completeInput: Bool,
        requireIdsForPatch: Bool
    ) -> Result<Void, TodoPlanValidationError> {
        if entries.count > SessionTodoBudgets.maxEntries {
            return .failure(.tooManyEntries)
        }
        var seenIds = Set<String>()
        for entry in entries {
            let text = (entry["text"] as? String) ?? ""
            if text.contains("\0") || text.count > SessionTodoBudgets.maxTextChars {
                return .failure(.textTooLong)
            }
            if let entryId = entry["entryId"] as? String {
                if entryId.contains("\0") || entryId.count > SessionTodoBudgets.maxEntryIdChars {
                    return .failure(.entryIdTooLong)
                }
                if !entryId.isEmpty && !seenIds.insert(entryId).inserted {
                    return .failure(.duplicateEntryId)
                }
            }
        }
        switch semantics {
        case .replaceComplete:
            if !completeInput {
                return .failure(.incompleteReplaceForbidden)
            }
            return .success(())
        case .clear:
            if !entries.isEmpty || !remove.isEmpty {
                return .failure(.clearMustBeEmpty)
            }
            return .success(())
        case .patch:
            if requireIdsForPatch {
                for entry in entries {
                    let raw = (entry["entryId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                    if raw.isEmpty {
                        return .failure(.missingEntryId)
                    }
                }
            }
            return .success(())
        case .split:
            if entries.count < 2 {
                return .failure(.splitRequiresMultipleChildren)
            }
            for entry in entries {
                let rawId = (entry["entryId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if rawId.isEmpty {
                    return .failure(.missingEntryId)
                }
                let rawSupersedes = (entry["supersedesId"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if rawSupersedes.isEmpty {
                    return .failure(.splitMissingSupersedesId)
                }
            }
            return .success(())
        case .unknown:
            return .failure(.invalidPayload)
        }
    }
}

public struct SessionWorkItemProtectionPolicy: Sendable, Equatable {
    public let pinned: Bool
    public let humanProtected: Bool
    public let lastEditor: WorkItemEditor
    public let revision: Int
    public let terminalLocked: Bool

    public init(
        pinned: Bool,
        humanProtected: Bool,
        lastEditor: WorkItemEditor,
        revision: Int,
        terminalLocked: Bool
    ) {
        self.pinned = pinned
        self.humanProtected = humanProtected
        self.lastEditor = lastEditor
        self.revision = revision
        self.terminalLocked = terminalLocked
    }

    public func validateMutation(
        actor: WorkItemEditor,
        expectedRevision: Int?,
        isCallerChosenCreate: Bool,
        targetStatus: SessionWorkItemStatus,
        forgeUserConfirmed: Bool
    ) -> WorkItemConflictCode? {
        guard let expectedRevision else {
            return .revisionConflict
        }
        if isCallerChosenCreate {
            if expectedRevision != 0 || revision != 0 {
                return .revisionConflict
            }
            return nil
        }
        if expectedRevision != revision {
            return .revisionConflict
        }
        if actor != .human {
            if forgeUserConfirmed || pinned || humanProtected || lastEditor == .human {
                return .humanProtected
            }
            if terminalLocked || targetStatus.isTerminal {
                return .terminalLocked
            }
        }
        return nil
    }
}
