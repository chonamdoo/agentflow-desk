import Foundation

public struct ApprovalRefusal: Sendable, Equatable {
    public let code: String
    public let message: String

    public init(code: String, message: String) {
        self.code = code
        self.message = message
    }
}

public struct InboxState: Sendable, Equatable {
    public var approvals: [ApprovalRequest]
    public var selectedApprovalId: String?
    public var isLoading: Bool
    public var pendingSubmissionIds: Set<String>
    /// Server-accepted decisions still waiting for the next authoritative snapshot to drop them.
    public var acceptedMessages: [String: String]
    public fileprivate(set) var acceptedDecisions: [String: ApprovalResolution] = [:]
    public fileprivate(set) var acceptedSources: [String: ApprovalSource] = [:]
    public fileprivate(set) var resolvedMessages: [String: String] = [:]
    public fileprivate(set) var resolvedDecisions: [String: ApprovalResolution] = [:]
    public fileprivate(set) var resolvedSources: [String: ApprovalSource] = [:]
    public fileprivate(set) var resolvedOrder: [String] = []
    public fileprivate(set) var refusalOrder: [String] = []
    public fileprivate(set) var submissionKeys: [String: ApprovalDraftKey] = [:]
    public fileprivate(set) var submissionSources: [String: ApprovalSource] = [:]
    public fileprivate(set) var submissionAttempts: [String: Int] = [:]
    public fileprivate(set) var decisionAttempt = 0
    public fileprivate(set) var outcomeKeys: [String: ApprovalDraftKey] = [:]
    public fileprivate(set) var pendingDecisions: [String: ApprovalResolution] = [:]
    public fileprivate(set) var denialDrafts: [ApprovalDraftKey: String] = [:]
    public fileprivate(set) var denialDraftOrder: [ApprovalDraftKey] = []
    public fileprivate(set) var loadGeneration = 0
    public fileprivate(set) var connectionGeneration = 0
    public internal(set) var outboundSends: [String: OutboundSendCard] = [:]
    public internal(set) var outboundSendAttempt = 0
    public internal(set) var settledSendCount = 0
    public var refusals: [String: ApprovalRefusal]
    public var decisionErrors: [String: String] = [:]
    public var refusalBanner: String?
    public var errorMessage: String?
    public var toolApprovalsWarning: String?

    public static let resolvedMessageLimit = 20
    public static let denialDraftLimit = 20
    public static let settledRefusalLimit = 20

    public init(
        approvals: [ApprovalRequest] = [],
        selectedApprovalId: String? = nil,
        isLoading: Bool = false,
        pendingSubmissionIds: Set<String> = [],
        acceptedMessages: [String: String] = [:],
        refusals: [String: ApprovalRefusal] = [:],
        refusalBanner: String? = nil,
        errorMessage: String? = nil,
        toolApprovalsWarning: String? = nil
    ) {
        self.approvals = approvals
        self.selectedApprovalId = selectedApprovalId
        self.isLoading = isLoading
        self.pendingSubmissionIds = pendingSubmissionIds
        self.acceptedMessages = acceptedMessages
        self.refusals = refusals
        self.refusalBanner = refusalBanner
        self.errorMessage = errorMessage
        self.toolApprovalsWarning = toolApprovalsWarning
    }

    mutating func fetchApprovals() -> InboxEffect {
        loadGeneration += 1
        return .fetchApprovals(generation: loadGeneration)
    }

    public func denialDraft(for approval: ApprovalRequest) -> String {
        denialDrafts[ApprovalDraftKey(approval: approval)] ?? ""
    }

    public func settledMessage(for approvalId: String) -> String? {
        acceptedMessages[approvalId] ?? resolvedMessages[approvalId]
    }

    public func settledDecision(for approvalId: String) -> ApprovalResolution? {
        acceptedDecisions[approvalId] ?? resolvedDecisions[approvalId]
    }

    public func settledSource(for approvalId: String) -> ApprovalSource? {
        acceptedSources[approvalId] ?? resolvedSources[approvalId]
    }

    public func canonicalApprovalId(_ requestedId: String) -> String {
        func isKnown(_ id: String) -> Bool {
            approvals.contains { $0.id == id } || settledMessage(for: id) != nil
        }
        let toolId = ApprovalRequest.sessionToolId(requestedId)
        return !isKnown(requestedId) && isKnown(toolId) ? toolId : requestedId
    }

    fileprivate mutating func forgetSubmission(_ approvalId: String) {
        pendingSubmissionIds.remove(approvalId)
        pendingDecisions[approvalId] = nil
        submissionKeys[approvalId] = nil
        submissionSources[approvalId] = nil
        submissionAttempts[approvalId] = nil
    }

    fileprivate mutating func setDenialDraft(_ key: ApprovalDraftKey, _ text: String?) {
        denialDraftOrder.removeAll { $0 == key }
        denialDrafts[key] = text
        if text != nil { denialDraftOrder.append(key) }
    }

    fileprivate mutating func retainDenialDrafts(liveKeys: Set<ApprovalDraftKey>, liveIds: Set<String>) {
        let candidates = denialDraftOrder.filter { liveKeys.contains($0) || !liveIds.contains($0.requestId) }
        let dropped = Set(candidates.filter { !liveKeys.contains($0) }.dropLast(Self.denialDraftLimit))
        denialDraftOrder = candidates.filter { !dropped.contains($0) }
        let kept = Set(denialDraftOrder)
        denialDrafts = denialDrafts.filter { kept.contains($0.key) }
    }

    internal mutating func setRefusal(_ refusal: ApprovalRefusal?, for approvalId: String) {
        refusalOrder.removeAll { $0 == approvalId }
        refusals[approvalId] = refusal
        if refusal != nil { refusalOrder.append(approvalId) }
    }

    fileprivate mutating func retainRefusals(liveIds: Set<String>, settledCodes: Set<String>) {
        let surviving = refusals.filter {
            liveIds.contains($0.key) || settledCodes.contains($0.value.code)
        }
        var order = refusalOrder.filter { surviving[$0] != nil }
        for id in surviving.keys.sorted() where !order.contains(id) {
            order.append(id)
        }
        let dropped = Set(order.filter { !liveIds.contains($0) }.dropLast(Self.settledRefusalLimit))
        refusalOrder = order.filter { !dropped.contains($0) }
        let kept = Set(refusalOrder)
        refusals = surviving.filter { kept.contains($0.key) }
    }

    fileprivate mutating func forgetOutcome(_ approvalId: String) {
        acceptedMessages[approvalId] = nil
        acceptedDecisions[approvalId] = nil
        acceptedSources[approvalId] = nil
        setRefusal(nil, for: approvalId)
        decisionErrors[approvalId] = nil
        outcomeKeys[approvalId] = nil
        resolvedMessages[approvalId] = nil
        resolvedDecisions[approvalId] = nil
        resolvedSources[approvalId] = nil
        resolvedOrder.removeAll { $0 == approvalId }
    }

    fileprivate mutating func settleResolved(liveIds: Set<String>) {
        for id in acceptedMessages.keys.sorted() where !liveIds.contains(id) {
            resolvedOrder.removeAll { $0 == id }
            resolvedOrder.append(id)
            resolvedMessages[id] = acceptedMessages[id]
            resolvedDecisions[id] = acceptedDecisions[id]
            resolvedSources[id] = acceptedSources[id]
        }
        resolvedOrder = Array(resolvedOrder.filter { !liveIds.contains($0) }.suffix(Self.resolvedMessageLimit))
        let kept = Set(resolvedOrder)
        resolvedMessages = resolvedMessages.filter { kept.contains($0.key) }
        resolvedDecisions = resolvedDecisions.filter { kept.contains($0.key) }
        resolvedSources = resolvedSources.filter { kept.contains($0.key) }
        acceptedMessages = acceptedMessages.filter { liveIds.contains($0.key) }
        acceptedDecisions = acceptedDecisions.filter { liveIds.contains($0.key) }
        acceptedSources = acceptedSources.filter { liveIds.contains($0.key) }
    }

    fileprivate mutating func pruneOutcomeKeys() {
        outcomeKeys = outcomeKeys.filter {
            acceptedMessages[$0.key] != nil || resolvedMessages[$0.key] != nil || refusals[$0.key] != nil
                || decisionErrors[$0.key] != nil || submissionKeys[$0.key] != nil
        }
    }

    fileprivate func ownsSubmission(_ key: ApprovalDraftKey, connection: Int, attempt: Int) -> Bool {
        connection == connectionGeneration && submissionKeys[key.requestId] == key
            && submissionAttempts[key.requestId] == attempt
    }

    fileprivate func nextConnection(errorMessage: String? = nil) -> InboxState {
        var cleared = InboxState(errorMessage: errorMessage)
        cleared.connectionGeneration = connectionGeneration + 1
        cleared.decisionAttempt = decisionAttempt
        cleared.outboundSendAttempt = outboundSendAttempt
        return cleared
    }
}

public enum InboxIntent: Sendable, Equatable {
    case load
    case loaded([ApprovalRequest], generation: Int)
    case loadedWithWarning([ApprovalRequest], toolApprovalsWarning: String?, generation: Int)
    case loadFailed(String, generation: Int, unauthorized: Bool)
    case select(String?)
    case decide(approvalId: String, decision: ApprovalResolution, reason: String? = nil)
    case decisionSubmitted(ApprovalOutcome, key: ApprovalDraftKey, connection: Int, attempt: Int)
    case decisionFailed(key: ApprovalDraftKey, message: String, connection: Int, attempt: Int)
    case sendSettled(approvalId: String, result: OutboundSendResult, connection: Int, attempt: Int)
    case checkSend(approvalId: String)
    case updateDenialDraft(ApprovalDraftKey, String)
    case dismissNotice
    case resetForConnectionChange
    case accessLost(String)
}

public enum InboxEffect: Sendable, Equatable {
    case fetchApprovals(generation: Int)
    case observeApprovals([ApprovalRequest])
    case sessionUnauthorized
    case executeDecision(approval: ApprovalRequest, decision: ApprovalResolution, reason: String? = nil, connection: Int, attempt: Int)
    case executeSend(approval: ApprovalRequest, connection: Int, attempt: Int)
}

public struct InboxReducer: MviReducer {
    private static let settledElsewhereCodes: Set<String> = [
        "approval_already_consumed",
        "approval_already_consumed_or_mismatched",
        "approval_not_found",
        "approval_not_pending",
        "ticket_already_consumed",
        "approval_expired",
        "policy_epoch_mismatch"
    ]

    public init() {}

    public func reduce(state: InboxState, intent: InboxIntent) -> ReduceResult<InboxState, InboxEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            let fetch = next.fetchApprovals()
            return ReduceResult(state: next, effects: [fetch])

        case .loaded(let items, let generation):
            return Self.applyLoaded(state: next, items: items, toolApprovalsWarning: nil, generation: generation)

        case .loadedWithWarning(let items, let toolApprovalsWarning, let generation):
            return Self.applyLoaded(state: next, items: items, toolApprovalsWarning: toolApprovalsWarning, generation: generation)

        case .loadFailed(let message, let generation, let unauthorized):
            guard generation == next.loadGeneration else { return ReduceResult(state: next) }
            guard !unauthorized else {
                var cleared = next.nextConnection(errorMessage: message)
                cleared.loadGeneration = next.loadGeneration
                return ReduceResult(state: cleared, effects: [.sessionUnauthorized])
            }
            next.isLoading = false
            next.errorMessage = message
            OutboundSendReducer.loadFailed(&next)
            return ReduceResult(state: next)

        case .select(let id):
            next.selectedApprovalId = id
            return ReduceResult(state: next)

        case .decide(let approvalId, let decision, let reason):
            guard let approval = next.approvals.first(where: { $0.id == approvalId })
                ?? next.outboundSends[approvalId].flatMap({ $0.isRefused ? $0.approval : nil }) else {
                return ReduceResult(state: next)
            }
            guard !next.pendingSubmissionIds.contains(approvalId),
                  next.acceptedMessages[approvalId] == nil else {
                return ReduceResult(state: next)
            }
            if let send = OutboundSendReducer.decide(next, approval: approval, decision: decision) { return send }
            OutboundSendReducer.approving(&next, approval: approval, decision: decision)
            let key = ApprovalDraftKey(approval: approval)
            next.decisionAttempt += 1
            next.pendingSubmissionIds.insert(approvalId)
            next.pendingDecisions[approvalId] = decision
            next.submissionKeys[approvalId] = key
            next.submissionSources[approvalId] = approval.source
            next.submissionAttempts[approvalId] = next.decisionAttempt
            next.outcomeKeys[approvalId] = key
            next.decisionErrors.removeValue(forKey: approvalId)
            next.refusalBanner = nil
            next.setRefusal(nil, for: approvalId)
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.executeDecision(
                    approval: approval,
                    decision: decision,
                    reason: reason,
                    connection: next.connectionGeneration,
                    attempt: next.decisionAttempt
                )]
            )

        case .decisionSubmitted(let outcome, let key, let connection, let attempt):
            guard outcome.approvalId == key.requestId,
                  next.ownsSubmission(key, connection: connection, attempt: attempt) else { return ReduceResult(state: next) }
            let submittedSource = next.submissionSources[key.requestId]
            next.forgetSubmission(key.requestId)
            next.outcomeKeys[key.requestId] = key
            if let send = OutboundSendReducer.decided(&next, outcome: outcome) { return send }
            if let refusalCode = outcome.refusalCode {
                next.refusalBanner = "[\(refusalCode)] \(outcome.message)"
                next.setRefusal(ApprovalRefusal(code: refusalCode, message: outcome.message), for: key.requestId)
                let liveIds = Set(next.approvals.map(\.id))
                next.retainRefusals(liveIds: liveIds, settledCodes: Self.settledElsewhereCodes)
                next.pruneOutcomeKeys()
                if Self.settledElsewhereCodes.contains(refusalCode) {
                    let fetch = next.fetchApprovals()
                    return ReduceResult(state: next, effects: [fetch])
                }
                return ReduceResult(state: next)
            }
            next.setRefusal(nil, for: key.requestId)
            next.acceptedMessages[key.requestId] = outcome.message
            next.acceptedDecisions[key.requestId] = outcome.decision
            next.acceptedSources[key.requestId] = submittedSource
            next.setDenialDraft(key, nil)
            let fetch = next.fetchApprovals()
            return ReduceResult(state: next, effects: [fetch])

        case .decisionFailed(let key, let message, let connection, let attempt):
            guard next.ownsSubmission(key, connection: connection, attempt: attempt) else { return ReduceResult(state: next) }
            next.forgetSubmission(key.requestId)
            next.outcomeKeys[key.requestId] = key
            let liveIds = Set(next.approvals.map(\.id))
            next.decisionErrors = next.decisionErrors.filter { liveIds.contains($0.key) || $0.key == next.selectedApprovalId }
            let shown = OutboundSendReducer.undecided(&next, approvalId: key.requestId, message: message)
            next.decisionErrors[key.requestId] = shown
            return ReduceResult(state: next)

        case .sendSettled(let approvalId, let result, let connection, let attempt):
            guard var settled = OutboundSendReducer.settled(
                next, approvalId: approvalId, result: result, connection: connection, attempt: attempt
            ) else { return ReduceResult(state: next) }
            let fetch = settled.fetchApprovals()
            return ReduceResult(state: settled, effects: [fetch])

        case .checkSend(let approvalId):
            return OutboundSendReducer.checkAgain(next, approvalId: approvalId)

        case .updateDenialDraft(let key, let text):
            if text.isEmpty {
                next.setDenialDraft(key, nil)
            } else if next.approvals.contains(where: { ApprovalDraftKey(approval: $0) == key }),
                      next.acceptedMessages[key.requestId] == nil {
                next.setDenialDraft(key, text)
            }
            return ReduceResult(state: next)

        case .dismissNotice:
            next.refusalBanner = nil
            next.decisionErrors.removeAll()
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .accessLost(let message):
            var cleared = next.nextConnection(errorMessage: message)
            cleared.loadGeneration = next.loadGeneration + 1
            return ReduceResult(state: cleared)

        case .resetForConnectionChange:
            var cleared = next.nextConnection()
            cleared.loadGeneration = next.loadGeneration + 1
            return ReduceResult(state: cleared)
        }
    }

    private static func applyLoaded(
        state: InboxState,
        items: [ApprovalRequest],
        toolApprovalsWarning: String?,
        generation: Int
    ) -> ReduceResult<InboxState, InboxEffect> {
        var next = state
        guard generation == next.loadGeneration else { return ReduceResult(state: next) }
        next.isLoading = false
        next.errorMessage = nil
        next.toolApprovalsWarning = toolApprovalsWarning
        next.approvals = ApprovalRequest.sortNarrowFirst(items)
        let liveIds = Set(next.approvals.map(\.id))
        let liveDraftKeys = Set(next.approvals.map(ApprovalDraftKey.init(approval:)))
        let liveKeyById = Dictionary(next.approvals.map { ($0.id, ApprovalDraftKey(approval: $0)) }, uniquingKeysWith: { first, _ in first })
        let replaced: (String, ApprovalDraftKey) -> Bool = { id, key in liveKeyById[id].map { $0 != key } ?? false }
        for (id, key) in next.submissionKeys where replaced(id, key) {
            next.forgetSubmission(id)
        }
        for (id, key) in next.outcomeKeys where replaced(id, key) {
            next.forgetOutcome(id)
        }
        next.settleResolved(liveIds: liveIds)
        let confirmed = OutboundSendReducer.loaded(&next)
        next.retainDenialDrafts(liveKeys: liveDraftKeys, liveIds: liveIds)
        next.retainRefusals(liveIds: liveIds, settledCodes: Self.settledElsewhereCodes)
        next.pruneOutcomeKeys()
        if let selected = next.selectedApprovalId,
           !next.approvals.contains(where: { $0.id == selected }) {
            next.selectedApprovalId = next.approvals.first?.id
        }
        return ReduceResult(state: next, effects: [.observeApprovals(items.filter { !$0.awaitingSend })] + confirmed)
    }
}

public enum McpFailureSource: String, Sendable, Equatable {
    case load
    case toggle
}

fileprivate struct PendingQuotedBotDraft: Sendable, Equatable {
    let originalDraft: String
    let quoteBlock: String
}

public struct BotsState: Sendable, Equatable {
    public var bots: [BotSummary]
    public var rooms: [RoomSummary]
    public var selectedBotId: String?
    public var deliverables: [DeliverableReceipt]
    /// Runs the server accepted for a prompt, by bot; the transcript only changes via the stream.
    public var sendingPromptBotIds: Set<String> = []
    public var sentPromptCounts: [String: Int] = [:]
    public var botModels: [String: String] = [:]
    public var queuedRunIds: [String: String]
    public var acceptedSubmissions: [String: String]
    /// Form submissions the server refused or that failed in transit, with the reason.
    public var failedSubmissions: [String: String]
    public var pendingSubmissions: Set<String>
    /// Last composer prompt failure, by bot.
    public var promptErrors: [String: String]
    /// Rooms / deliverables / run-diff reads that failed; shown, never swallowed.
    public var detailError: String?
    public var detailErrorBotId: String?
    public var mcpInstalls: [McpInstallSummary]
    public var mcpBusyInstallIds: Set<String>
    public var mcpError: String?
    public var mcpErrorSource: McpFailureSource?
    public var routinesByBotId: [String: [BotRoutineSummary]]
    public var routineBusyIds: Set<String>
    public var routineError: String?
    public var botToggleBusyIds: Set<String>
    public var botToggleError: String?
    public var browserCapabilitiesByBotId: [String: BotBrowserCapabilities]
    public var browserWallRequestByBotId: [String: BrowserWallRequest] = [:]
    public var workflowRuns: [WorkflowRunSummary]
    public var handoffsByRunId: [String: [WorkflowHandoffSummary]]
    public var workflowBusyRunIds: Set<String>
    public var workflowError: String?
    public var templatesCatalog: BotTemplatesCatalog?
    public var templatesLoading: Bool
    public var templatesError: String?
    public var connectors: [ConnectorHealthSummary]
    public var connectorsError: String?
    public var resumableSessions: [ResumableSessionSummary]
    public var resumableBusySessionIds: Set<String>
    public var resumableNotice: String?
    public var resumableError: String?
    public var mcpPreviewByBotId: [String: [McpPreviewServer]]
    public var mcpPreviewError: String?
    public var botIntegrationsByBotId: [String: [BotIntegrationItem]]
    public var botIntegrationsError: String?
    public var automationsByBotId: [String: [BotAutomationSummary]]
    public var automationsError: String?
    public var chatMessagesByBotId: [String: [BotChatMessage]]
    public var chatConversationIdByBotId: [String: String]
    public var chatLoadGenerationByBotId: [String: Int]
    public var fetchingChatBotIds: Set<String> = []
    public var chatLoadsByBotId: [String: Int] = [:]
    public var chatMessagesErrorByBotId: [String: String]
    public var botStopGeneration: Int = 0
    public var nextBotStopRequestId: Int = 0
    public var conversationStops: [BotStopKey: BotStopRecord] = [:]
    public var liveStopTargets: [String: BotStopTarget] = [:]
    public var handoffDraftsByBotId: [String: String]
    public var draftsByBotId: [String: ComposerDraftSnapshot]
    public var pendingSubmissionsByBotId: [String: PendingComposerSubmission]
    fileprivate var pendingQuotedDraftsByBotId: [String: PendingQuotedBotDraft] = [:]
    public var attachedMaterialByBotId: [String: AttachedMaterialDraft]
    public var materialRefusalByBotId: [String: MaterialSendRefusalKind]
    public var resultChecklistsByKey: [String: BotResultChecklistSnapshot]
    public var checklistBusyKeys: Set<String>
    fileprivate var pendingChecklistRefreshes: Set<String> = []
    public var checklistErrorsByKey: [String: String]
    public var deletingBotIds: Set<String>
    public var botDeleteError: String?
    public var lastDeletedBotId: String?
    public var isCreatingRoom: Bool
    public var roomActionError: String?
    public var lastCreatedRoom: RoomSummary?
    public var isLoading: Bool
    public var errorMessage: String?

    public init(
        bots: [BotSummary] = [],
        rooms: [RoomSummary] = [],
        selectedBotId: String? = nil,
        deliverables: [DeliverableReceipt] = [],
        queuedRunIds: [String: String] = [:],
        acceptedSubmissions: [String: String] = [:],
        failedSubmissions: [String: String] = [:],
        pendingSubmissions: Set<String> = [],
        promptErrors: [String: String] = [:],
        detailError: String? = nil,
        detailErrorBotId: String? = nil,
        mcpInstalls: [McpInstallSummary] = [],
        mcpBusyInstallIds: Set<String> = [],
        mcpError: String? = nil,
        mcpErrorSource: McpFailureSource? = nil,
        routinesByBotId: [String: [BotRoutineSummary]] = [:],
        routineBusyIds: Set<String> = [],
        routineError: String? = nil,
        botToggleBusyIds: Set<String> = [],
        botToggleError: String? = nil,
        browserCapabilitiesByBotId: [String: BotBrowserCapabilities] = [:],
        workflowRuns: [WorkflowRunSummary] = [],
        handoffsByRunId: [String: [WorkflowHandoffSummary]] = [:],
        workflowBusyRunIds: Set<String> = [],
        workflowError: String? = nil,
        templatesCatalog: BotTemplatesCatalog? = nil,
        templatesLoading: Bool = false,
        templatesError: String? = nil,
        connectors: [ConnectorHealthSummary] = [],
        connectorsError: String? = nil,
        resumableSessions: [ResumableSessionSummary] = [],
        resumableBusySessionIds: Set<String> = [],
        resumableNotice: String? = nil,
        resumableError: String? = nil,
        mcpPreviewByBotId: [String: [McpPreviewServer]] = [:],
        mcpPreviewError: String? = nil,
        botIntegrationsByBotId: [String: [BotIntegrationItem]] = [:],
        botIntegrationsError: String? = nil,
        automationsByBotId: [String: [BotAutomationSummary]] = [:],
        automationsError: String? = nil,
        chatMessagesByBotId: [String: [BotChatMessage]] = [:],
        chatConversationIdByBotId: [String: String] = [:],
        chatLoadGenerationByBotId: [String: Int] = [:],
        chatMessagesErrorByBotId: [String: String] = [:],
        handoffDraftsByBotId: [String: String] = [:],
        draftsByBotId: [String: ComposerDraftSnapshot] = [:],
        pendingSubmissionsByBotId: [String: PendingComposerSubmission] = [:],
        attachedMaterialByBotId: [String: AttachedMaterialDraft] = [:],
        materialRefusalByBotId: [String: MaterialSendRefusalKind] = [:],
        resultChecklistsByKey: [String: BotResultChecklistSnapshot] = [:],
        checklistBusyKeys: Set<String> = [],
        checklistErrorsByKey: [String: String] = [:],
        deletingBotIds: Set<String> = [],
        botDeleteError: String? = nil,
        lastDeletedBotId: String? = nil,
        isCreatingRoom: Bool = false,
        roomActionError: String? = nil,
        lastCreatedRoom: RoomSummary? = nil,
        isLoading: Bool = false,
        errorMessage: String? = nil
    ) {
        self.bots = bots
        self.rooms = rooms
        self.selectedBotId = selectedBotId
        self.deliverables = deliverables
        self.queuedRunIds = queuedRunIds
        self.acceptedSubmissions = acceptedSubmissions
        self.failedSubmissions = failedSubmissions
        self.pendingSubmissions = pendingSubmissions
        self.promptErrors = promptErrors
        self.detailError = detailError
        self.detailErrorBotId = detailErrorBotId
        self.mcpInstalls = mcpInstalls
        self.mcpBusyInstallIds = mcpBusyInstallIds
        self.mcpError = mcpError
        self.mcpErrorSource = mcpErrorSource
        self.routinesByBotId = routinesByBotId
        self.routineBusyIds = routineBusyIds
        self.routineError = routineError
        self.botToggleBusyIds = botToggleBusyIds
        self.botToggleError = botToggleError
        self.browserCapabilitiesByBotId = browserCapabilitiesByBotId
        self.workflowRuns = workflowRuns
        self.handoffsByRunId = handoffsByRunId
        self.workflowBusyRunIds = workflowBusyRunIds
        self.workflowError = workflowError
        self.templatesCatalog = templatesCatalog
        self.templatesLoading = templatesLoading
        self.templatesError = templatesError
        self.connectors = connectors
        self.connectorsError = connectorsError
        self.resumableSessions = resumableSessions
        self.resumableBusySessionIds = resumableBusySessionIds
        self.resumableNotice = resumableNotice
        self.resumableError = resumableError
        self.mcpPreviewByBotId = mcpPreviewByBotId
        self.mcpPreviewError = mcpPreviewError
        self.botIntegrationsByBotId = botIntegrationsByBotId
        self.botIntegrationsError = botIntegrationsError
        self.automationsByBotId = automationsByBotId
        self.automationsError = automationsError
        self.chatMessagesByBotId = chatMessagesByBotId
        self.chatConversationIdByBotId = chatConversationIdByBotId
        self.chatLoadGenerationByBotId = chatLoadGenerationByBotId
        self.chatMessagesErrorByBotId = chatMessagesErrorByBotId
        self.handoffDraftsByBotId = handoffDraftsByBotId
        self.draftsByBotId = draftsByBotId
        self.pendingSubmissionsByBotId = pendingSubmissionsByBotId
        self.attachedMaterialByBotId = attachedMaterialByBotId
        self.materialRefusalByBotId = materialRefusalByBotId
        self.resultChecklistsByKey = resultChecklistsByKey
        self.checklistBusyKeys = checklistBusyKeys
        self.checklistErrorsByKey = checklistErrorsByKey
        self.deletingBotIds = deletingBotIds
        self.botDeleteError = botDeleteError
        self.lastDeletedBotId = lastDeletedBotId
        self.isCreatingRoom = isCreatingRoom
        self.roomActionError = roomActionError
        self.lastCreatedRoom = lastCreatedRoom
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }
}

public enum BotsIntent: Sendable, Equatable {
    case load
    case loaded([BotSummary])
    case loadFailed(String)
    case selectBot(String)
    case stageHandoffDraft(botId: String, prompt: String)
    case consumeHandoffDraft(botId: String)
    case updateBotDraft(botId: String, draft: ComposerDraftSnapshot)
    case attachMaterial(botId: String, material: AttachedMaterialDraft)
    case clearAttachedMaterial(botId: String)
    case dismissMaterialRefusal(botId: String)
    case botDetailLoaded(botId: String, detail: BotDetailSnapshot)
    case deliverablesLoaded([DeliverableReceipt])
    case sendPrompt(botId: String, prompt: String, model: ComposerModel? = nil, attachments: [ChatAttachmentDraft] = [], deepDrill: Bool? = nil, materialRef: MaterialRef? = nil)
    case promptQueued(botId: String, runId: String?)
    case promptAccepted(botId: String, result: BotChatSendResult)
    case promptFailed(botId: String, message: String, refusal: MaterialSendRefusalKind? = nil)
    case submitGenUi(botId: String, blockId: String, values: [String: String])
    case submitGenUiOnHost(host: RemoteHostProfile, botId: String, blockId: String, values: [String: String])
    case genUiSubmitted(GenUiSubmission, key: String? = nil)
    case genUiFailed(blockId: String, message: String, key: String? = nil)
    case loadResultChecklist(botId: String, blockId: String)
    case resultChecklistLoaded(BotResultChecklistSnapshot)
    case resultChecklistFailed(botId: String, blockId: String, message: String)
    case toggleResultChecklistItem(botId: String, blockId: String, itemId: String, checked: Bool, conversationId: String?)
    case roomsLoaded([RoomSummary])
    case detailFailed(String)
    case loadMcpInstalls
    case mcpInstallsLoaded([McpInstallSummary])
    case toggleMcpForBot(installId: String, botId: String, enabled: Bool)
    case mcpToggled(McpInstallSummary)
    case mcpLoadFailed(String)
    case mcpToggleFailed(String)
    case toggleBotState(botId: String, active: Bool)
    case botStateUpdated(BotSummary)
    case botToggleFailed(String)
    case toggleRoutine(botId: String, routineId: String, paused: Bool)
    case routineToggled(botId: String, routine: BotRoutineSummary)
    case routineFailed(String)
    case loadWorkflows(botId: String?)
    case workflowsLoaded([WorkflowRunSummary])
    case handoffsLoaded(runId: String, handoffs: [WorkflowHandoffSummary])
    case completeWorkflowHandoff(runId: String, handoffId: String, decision: ApprovalResolution, reason: String?)
    case workflowHandoffCompleted(WorkflowRunSummary)
    case workflowFailed(String)
    case loadTemplates(botId: String?)
    case templatesLoaded(BotTemplatesCatalog)
    case templatesFailed(String)
    case loadConnectors
    case connectorsLoaded([ConnectorHealthSummary])
    case connectorsFailed(String)
    case resolveBrowserWall(botId: String, action: String, runId: String?, wallAt: String)
    case browserWallResolved(botId: String, runId: String?, wallAt: String)
    case browserWallFailed(botId: String, runId: String?, wallAt: String, message: String)
    case loadResumableSessions
    case resumableSessionsLoaded([ResumableSessionSummary])
    case resumableLoadFailed(String)
    case resumeSessionRecovery(sessionId: String)
    case sessionRecoveryResumed(ResumeRecoveryOutcome)
    case sessionRecoveryFailed(sessionId: String, message: String)
    case dismissResumableNotice
    case loadMcpPreview(projectId: String?, botId: String)
    case mcpPreviewLoaded(botId: String, servers: [McpPreviewServer])
    case mcpPreviewFailed(String)
    case loadBotIntegrations(botId: String)
    case botIntegrationsLoaded(botId: String, items: [BotIntegrationItem])
    case botIntegrationsFailed(String)
    case loadBotAutomations(botId: String)
    case botAutomationsLoaded(botId: String, items: [BotAutomationSummary])
    case botAutomationsFailed(String)
    case selectBotConversation(botId: String, conversationId: String?)
    case loadBotMessages(botId: String, conversationId: String? = nil)
    case botMessagesLoaded(botId: String, requestedConversationId: String? = nil, generation: Int? = nil, thread: BotChatThread)
    case botMessagesFailed(botId: String, requestedConversationId: String? = nil, generation: Int? = nil, message: String, isNotFound: Bool = false)
    case observeBotStopTarget(BotStopTarget)
    case stopBotConversation(BotStopTarget)
    case botConversationStopAccepted(key: BotStopKey, requestId: Int)
    case botConversationStopFailed(key: BotStopKey, requestId: Int, message: String)
    case botConversationTerminal(BotChatMessageEvent)
    case deleteBot(botId: String)
    case botDeleted(botId: String)
    case botDeleteFailed(botId: String, message: String)
    case clearDeletedBotNotice
    case createRoom(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?
    )
    case roomCreated(RoomSummary)
    case roomUpserted(RoomSummary)
    case roomCreationFailed(String)
    case clearRoomCreationNotice
    case resetForConnectionChange
}

public enum BotsEffect: Sendable, Equatable {
    case fetchBots
    case fetchRooms
    case fetchBotDetail(botId: String)
    case fetchDeliverables(botId: String)
    case dispatchPrompt(
        botId: String,
        prompt: String,
        conversationId: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        deepDrill: Bool? = nil
    )
    case dispatchPromptWithMaterial(
        botId: String,
        prompt: String,
        conversationId: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        deepDrill: Bool? = nil,
        materialRef: MaterialRef
    )
    case submitGenUi(botId: String, blockId: String, values: [String: String])
    case submitGenUiOnHost(host: RemoteHostProfile, botId: String, blockId: String, values: [String: String])
    case fetchResultChecklist(botId: String, blockId: String)
    case patchResultChecklistItem(
        botId: String,
        blockId: String,
        itemId: String,
        checked: Bool,
        conversationId: String?
    )
    case fetchMcpInstalls
    case patchMcpInstall(installId: String, botId: String, enabled: Bool)
    case patchBotState(botId: String, active: Bool)
    case patchBotRoutine(botId: String, routineId: String, paused: Bool)
    case fetchWorkflowRuns(botId: String?)
    case fetchWorkflowHandoffs(runId: String)
    case submitWorkflowHandoff(runId: String, handoffId: String, decision: ApprovalResolution, reason: String?)
    case fetchTemplates(botId: String?)
    case fetchConnectors
    case postBrowserWallResolve(botId: String, action: String, runId: String?, wallAt: String)
    case fetchResumableSessions
    case postResumeRecovery(sessionId: String)
    case fetchMcpPreview(projectId: String?, botId: String)
    case fetchBotIntegrations(botId: String)
    case fetchBotAutomations(botId: String)
    case fetchBotMessages(botId: String, conversationId: String? = nil, generation: Int = 0)
    case postBotConversationStop(key: BotStopKey, requestId: Int)
    case deleteBot(botId: String)
    case createRoom(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?
    )
}

public struct BotsReducer: MviReducer {
    public init() {}

    private func finishChecklistRequest(
        _ state: inout BotsState, botId: String, blockId: String
    ) -> ReduceResult<BotsState, BotsEffect> {
        let key = BotResultChecklistSnapshot.storageKey(botId: botId, blockId: blockId)
        if state.pendingChecklistRefreshes.remove(key) != nil {
            return ReduceResult(state: state, effects: [.fetchResultChecklist(botId: botId, blockId: blockId)])
        }
        state.checklistBusyKeys.remove(key)
        return ReduceResult(state: state)
    }

    public func reduce(state: BotsState, intent: BotsIntent) -> ReduceResult<BotsState, BotsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            next.detailError = nil
            next.detailErrorBotId = nil
            return ReduceResult(
                state: next,
                effects: [.fetchBots, .fetchRooms, .fetchMcpInstalls, .fetchWorkflowRuns(botId: nil), .fetchConnectors]
            )

        case .loaded(let bots):
            next.isLoading = false
            next.bots = bots
            return ReduceResult(state: next)

        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .selectBot(let botId):
            next.selectedBotId = botId
            next.routineError = nil
            next.botToggleError = nil
            next.workflowError = nil
            let effects: [BotsEffect] = [
                .fetchBotDetail(botId: botId),
                .fetchWorkflowRuns(botId: botId)
            ]
            return ReduceResult(state: next, effects: effects)

        case .stageHandoffDraft(let botId, let prompt):
            let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmed.isEmpty {
                next.handoffDraftsByBotId[botId] = trimmed
            }
            return ReduceResult(state: next)

        case .consumeHandoffDraft(let botId):
            next.handoffDraftsByBotId.removeValue(forKey: botId)
            return ReduceResult(state: next)

        case .updateBotDraft(let botId, let draft):
            if draft.hasDraftState {
                next.draftsByBotId[botId] = draft
            } else {
                next.draftsByBotId.removeValue(forKey: botId)
            }
            return ReduceResult(state: next)

        case .attachMaterial(let botId, let material):
            next.attachedMaterialByBotId[botId] = material
            next.materialRefusalByBotId.removeValue(forKey: botId)
            next.promptErrors[botId] = nil
            var existing = next.draftsByBotId[botId] ?? .empty
            existing.attachedMaterial = material
            next.draftsByBotId[botId] = existing
            return ReduceResult(state: next)

        case .clearAttachedMaterial(let botId):
            next.attachedMaterialByBotId.removeValue(forKey: botId)
            next.materialRefusalByBotId.removeValue(forKey: botId)
            if var existing = next.draftsByBotId[botId] {
                existing.attachedMaterial = nil
                if existing.hasDraftState {
                    next.draftsByBotId[botId] = existing
                } else {
                    next.draftsByBotId.removeValue(forKey: botId)
                }
            }
            return ReduceResult(state: next)

        case .dismissMaterialRefusal(let botId):
            next.materialRefusalByBotId.removeValue(forKey: botId)
            next.promptErrors[botId] = nil
            return ReduceResult(state: next)

        case .botDetailLoaded(let botId, let detail):
            next.botModels[botId] = detail.model
            next.deliverables = detail.deliverables
            next.routinesByBotId[botId] = detail.routines
            next.browserCapabilitiesByBotId[botId] = detail.browserCapabilities
            if let updatedBot = detail.bot,
               let idx = next.bots.firstIndex(where: { $0.id == updatedBot.id }) {
                next.bots[idx] = updatedBot
            }
            return ReduceResult(state: next)

        case .deliverablesLoaded(let receipts):
            next.deliverables = receipts
            return ReduceResult(state: next)

        case .sendPrompt(let botId, let prompt, let model, let attachments, let deepDrill, let explicitMaterialRef):
            guard MobileBotActionGate.allowsPrompt(
                state: next.bots.first(where: { $0.id == botId })?.state,
                toggling: next.botToggleBusyIds.contains(botId)
            ) else { return ReduceResult(state: next) }
            let hasText = !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            guard (hasText || !attachments.isEmpty), next.sendingPromptBotIds.insert(botId).inserted else { return ReduceResult(state: next) }
            let effectiveMaterialRef = explicitMaterialRef ?? next.attachedMaterialByBotId[botId]?.ref
            next.promptErrors[botId] = nil
            next.materialRefusalByBotId.removeValue(forKey: botId)
            next.pendingSubmissionsByBotId[botId] = PendingComposerSubmission(
                text: prompt,
                attachmentIds: Set(attachments.map(\.id)),
                materialRef: effectiveMaterialRef
            )
            if let quoted = Self.quotedBotDraft(
                prompt: prompt,
                originalDraft: next.draftsByBotId[botId]?.text ?? ""
            ) {
                next.pendingQuotedDraftsByBotId[botId] = quoted
            } else {
                next.pendingQuotedDraftsByBotId.removeValue(forKey: botId)
            }
            let activeConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            if let effectiveMaterialRef {
                return ReduceResult(
                    state: next,
                    effects: [
                        .dispatchPromptWithMaterial(
                            botId: botId,
                            prompt: prompt,
                            conversationId: activeConv,
                            model: model,
                            attachments: attachments,
                            deepDrill: deepDrill,
                            materialRef: effectiveMaterialRef
                        )
                    ]
                )
            }
            return ReduceResult(
                state: next,
                effects: [
                    .dispatchPrompt(
                        botId: botId,
                        prompt: prompt,
                        conversationId: activeConv,
                        model: model,
                        attachments: attachments,
                        deepDrill: deepDrill
                    )
                ]
            )

        case .promptQueued(let botId, let runId):
            next.sendingPromptBotIds.remove(botId)
            Self.reconcileSubmittedBotDraft(in: &next, botId: botId)
            next.sentPromptCounts[botId, default: 0] += 1
            next.queuedRunIds[botId] = runId
            let activeConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            let generation = (next.chatLoadGenerationByBotId[botId] ?? 0) + 1
            next.chatLoadGenerationByBotId[botId] = generation
            next.fetchingChatBotIds.insert(botId)
            return ReduceResult(
                state: next,
                effects: [.fetchBotMessages(botId: botId, conversationId: activeConv, generation: generation), .fetchBots]
            )

        case .promptAccepted(let botId, let result):
            next.sendingPromptBotIds.remove(botId)
            Self.reconcileSubmittedBotDraft(in: &next, botId: botId)
            next.sentPromptCounts[botId, default: 0] += 1
            next.queuedRunIds[botId] = result.linkedRunId
            let existingConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            let responseConv = BotMessageMergePolicy.normalizedId(result.conversationId)
            let resolvedConv = responseConv ?? existingConv
            let targetConvForFetch: String?
            if let resolvedConv, existingConv == nil || existingConv == resolvedConv {
                next.chatConversationIdByBotId[botId] = resolvedConv
                let appended = [result.userMessage, result.assistantMessage].compactMap { $0 }
                let scopedAppended = BotMessageMergePolicy.filterMessages(appended, conversationId: resolvedConv)
                if !scopedAppended.isEmpty {
                    let scopedExisting = BotMessageMergePolicy.filterMessages(
                        next.chatMessagesByBotId[botId] ?? [],
                        conversationId: resolvedConv
                    )
                    next.chatMessagesByBotId[botId] = BotMessageMergePolicy.mergeMessages(
                        existing: scopedExisting,
                        incoming: scopedAppended
                    )
                    next.chatMessagesErrorByBotId[botId] = nil
                    if next.detailErrorBotId == botId {
                        next.detailError = nil
                        next.detailErrorBotId = nil
                    }
                }
                targetConvForFetch = resolvedConv
            } else {
                targetConvForFetch = existingConv
            }
            let generation = (next.chatLoadGenerationByBotId[botId] ?? 0) + 1
            next.chatLoadGenerationByBotId[botId] = generation
            next.fetchingChatBotIds.insert(botId)
            return ReduceResult(
                state: next,
                effects: [.fetchBotMessages(botId: botId, conversationId: targetConvForFetch, generation: generation), .fetchBots]
            )

        case .promptFailed(let botId, let message, let refusal):
            next.sendingPromptBotIds.remove(botId)
            next.pendingSubmissionsByBotId.removeValue(forKey: botId)
            Self.restoreFailedQuotedBotDraft(in: &next, botId: botId)
            next.promptErrors[botId] = message
            if let refusal {
                next.materialRefusalByBotId[botId] = refusal
            }
            return ReduceResult(state: next)

        case .submitGenUi(let botId, let blockId, let values):
            guard !next.pendingSubmissions.contains(blockId), next.acceptedSubmissions[blockId] == nil else {
                return ReduceResult(state: next)
            }
            next.pendingSubmissions.insert(blockId)
            next.failedSubmissions[blockId] = nil
            return ReduceResult(state: next, effects: [.submitGenUi(botId: botId, blockId: blockId, values: values)])

        case .submitGenUiOnHost(let host, let botId, let blockId, let values):
            let key = GenUiSubmission.storageKey(hostId: host.id, botId: botId, blockId: blockId)
            guard !next.pendingSubmissions.contains(key), next.acceptedSubmissions[key] == nil else {
                return ReduceResult(state: next)
            }
            next.pendingSubmissions.insert(key)
            next.failedSubmissions[key] = nil
            return ReduceResult(
                state: next,
                effects: [.submitGenUiOnHost(host: host, botId: botId, blockId: blockId, values: values)]
            )

        case .genUiSubmitted(let submission, let target):
            let key = target ?? submission.blockId
            next.pendingSubmissions.remove(key)
            next.acceptedSubmissions[key] = submission.approvalId
            return ReduceResult(state: next, effects: [.fetchBots])

        case .genUiFailed(let blockId, let message, let target):
            let key = target ?? blockId
            next.pendingSubmissions.remove(key)
            next.failedSubmissions[key] = message
            return ReduceResult(state: next)

        case .loadResultChecklist(let botId, let blockId):
            let key = BotResultChecklistSnapshot.storageKey(botId: botId, blockId: blockId)
            guard next.checklistBusyKeys.insert(key).inserted else {
                next.pendingChecklistRefreshes.insert(key)
                return ReduceResult(state: next)
            }
            next.checklistErrorsByKey.removeValue(forKey: key)
            return ReduceResult(state: next, effects: [.fetchResultChecklist(botId: botId, blockId: blockId)])

        case .resultChecklistLoaded(let snapshot):
            let key = BotResultChecklistSnapshot.storageKey(botId: snapshot.botId, blockId: snapshot.blockId)
            next.resultChecklistsByKey[key] = snapshot
            next.checklistErrorsByKey.removeValue(forKey: key)
            return finishChecklistRequest(&next, botId: snapshot.botId, blockId: snapshot.blockId)

        case .resultChecklistFailed(let botId, let blockId, let message):
            let key = BotResultChecklistSnapshot.storageKey(botId: botId, blockId: blockId)
            next.checklistErrorsByKey[key] = message
            return finishChecklistRequest(&next, botId: botId, blockId: blockId)

        case .toggleResultChecklistItem(let botId, let blockId, let itemId, let checked, let conversationId):
            let storageKey = BotResultChecklistSnapshot.storageKey(botId: botId, blockId: blockId)
            guard next.checklistBusyKeys.insert(storageKey).inserted else {
                return ReduceResult(state: next)
            }
            next.checklistErrorsByKey.removeValue(forKey: storageKey)
            return ReduceResult(
                state: next,
                effects: [
                    .patchResultChecklistItem(
                        botId: botId,
                        blockId: blockId,
                        itemId: itemId,
                        checked: checked,
                        conversationId: conversationId
                    )
                ]
            )

        case .detailFailed(let message):
            next.detailError = message
            next.detailErrorBotId = nil
            return ReduceResult(state: next)

        case .roomsLoaded(let rooms):
            next.rooms = rooms
            return ReduceResult(state: next)

        case .loadMcpInstalls:
            next.mcpError = nil
            next.mcpErrorSource = nil
            return ReduceResult(state: next, effects: [.fetchMcpInstalls])

        case .mcpInstallsLoaded(let installs):
            next.mcpInstalls = installs
            next.mcpError = nil
            next.mcpErrorSource = nil
            return ReduceResult(state: next)

        case .toggleMcpForBot(let installId, let botId, let enabled):
            next.mcpBusyInstallIds.insert(installId)
            next.mcpError = nil
            next.mcpErrorSource = nil
            return ReduceResult(state: next, effects: [.patchMcpInstall(installId: installId, botId: botId, enabled: enabled)])

        case .mcpToggled(let updated):
            next.mcpBusyInstallIds.remove(updated.installId)
            next.mcpError = nil
            next.mcpErrorSource = nil
            if let idx = next.mcpInstalls.firstIndex(where: { $0.installId == updated.installId }) {
                next.mcpInstalls[idx] = updated
            } else {
                next.mcpInstalls.append(updated)
            }
            return ReduceResult(state: next)

        case .mcpLoadFailed(let message):
            next.mcpError = message
            next.mcpErrorSource = .load
            return ReduceResult(state: next)

        case .mcpToggleFailed(let message):
            next.mcpBusyInstallIds.removeAll()
            next.mcpError = message
            next.mcpErrorSource = .toggle
            return ReduceResult(state: next)

        case .toggleBotState(let botId, let active):
            next.botToggleBusyIds.insert(botId)
            next.botToggleError = nil
            return ReduceResult(state: next, effects: [.patchBotState(botId: botId, active: active)])

        case .botStateUpdated(let updatedBot):
            next.botToggleBusyIds.remove(updatedBot.id)
            next.botToggleError = nil
            if let idx = next.bots.firstIndex(where: { $0.id == updatedBot.id }) {
                next.bots[idx] = updatedBot
            } else {
                next.bots.append(updatedBot)
            }
            return ReduceResult(state: next)

        case .botToggleFailed(let message):
            next.botToggleBusyIds.removeAll()
            next.botToggleError = message
            return ReduceResult(state: next)

        case .toggleRoutine(let botId, let routineId, let paused):
            next.routineBusyIds.insert(routineId)
            next.routineError = nil
            return ReduceResult(state: next, effects: [.patchBotRoutine(botId: botId, routineId: routineId, paused: paused)])

        case .routineToggled(let botId, let updated):
            next.routineBusyIds.remove(updated.routineId)
            next.routineError = nil
            var list = next.routinesByBotId[botId] ?? []
            if let idx = list.firstIndex(where: { $0.routineId == updated.routineId }) {
                let existing = list[idx]
                list[idx] = existing.withPaused(updated.isPaused, state: updated.state)
            } else {
                list.append(updated)
            }
            next.routinesByBotId[botId] = list
            return ReduceResult(state: next)

        case .routineFailed(let message):
            next.routineBusyIds.removeAll()
            next.routineError = message
            return ReduceResult(state: next)

        case .loadWorkflows(let botId):
            next.workflowError = nil
            return ReduceResult(state: next, effects: [.fetchWorkflowRuns(botId: botId)])

        case .workflowsLoaded(let runs):
            if runs.isEmpty && next.selectedBotId == nil {
                next.workflowRuns = []
            } else {
                for run in runs {
                    if let idx = next.workflowRuns.firstIndex(where: { $0.workflowRunId == run.workflowRunId }) {
                        next.workflowRuns[idx] = run
                    } else {
                        next.workflowRuns.append(run)
                    }
                }
                if next.selectedBotId == nil {
                    let incomingIds = Set(runs.map(\.workflowRunId))
                    next.workflowRuns.removeAll { !incomingIds.contains($0.workflowRunId) }
                }
            }
            let handoffEffects: [BotsEffect] = runs
                .filter { $0.status.requiresHandoffAttention }
                .map { .fetchWorkflowHandoffs(runId: $0.workflowRunId) }
            return ReduceResult(state: next, effects: handoffEffects)

        case .handoffsLoaded(let runId, let handoffs):
            next.handoffsByRunId[runId] = handoffs
            return ReduceResult(state: next)

        case .completeWorkflowHandoff(let runId, let handoffId, let decision, let reason):
            next.workflowBusyRunIds.insert(runId)
            next.workflowError = nil
            return ReduceResult(
                state: next,
                effects: [.submitWorkflowHandoff(runId: runId, handoffId: handoffId, decision: decision, reason: reason)]
            )

        case .workflowHandoffCompleted(let updatedRun):
            next.workflowBusyRunIds.remove(updatedRun.workflowRunId)
            next.workflowError = nil
            if let idx = next.workflowRuns.firstIndex(where: { $0.workflowRunId == updatedRun.workflowRunId }) {
                next.workflowRuns[idx] = updatedRun
            } else {
                next.workflowRuns.insert(updatedRun, at: 0)
            }
            next.handoffsByRunId[updatedRun.workflowRunId] = nil
            return ReduceResult(state: next, effects: [.fetchWorkflowRuns(botId: updatedRun.botId)])

        case .workflowFailed(let message):
            next.workflowBusyRunIds.removeAll()
            next.workflowError = message
            return ReduceResult(state: next)

        case .loadTemplates(let botId):
            next.templatesLoading = true
            next.templatesError = nil
            return ReduceResult(state: next, effects: [.fetchTemplates(botId: botId)])

        case .templatesLoaded(let catalog):
            next.templatesLoading = false
            next.templatesCatalog = catalog
            next.templatesError = nil
            return ReduceResult(state: next)

        case .templatesFailed(let message):
            next.templatesLoading = false
            next.templatesError = message
            return ReduceResult(state: next)

        case .loadConnectors:
            next.connectorsError = nil
            return ReduceResult(state: next, effects: [.fetchConnectors])

        case .connectorsLoaded(let items):
            next.connectors = items
            next.connectorsError = nil
            return ReduceResult(state: next)

        case .connectorsFailed(let message):
            next.connectorsError = message
            return ReduceResult(state: next)

        case .resolveBrowserWall(let botId, let action, let runId, let wallAt):
            guard next.startsWallRequest(botId: botId, runId: runId, wallAt: wallAt) else {
                return ReduceResult(state: next)
            }
            next.browserWallRequestByBotId[botId] = BrowserWallRequest(
                action: action, runId: runId, wallAt: wallAt, phase: .sending
            )
            return ReduceResult(
                state: next,
                effects: [.postBrowserWallResolve(botId: botId, action: action, runId: runId, wallAt: wallAt)]
            )

        case .browserWallResolved(let botId, let runId, let wallAt):
            next.moveWallRequest(botId: botId, runId: runId, wallAt: wallAt, to: .accepted)
            return ReduceResult(state: next, effects: [.fetchBotDetail(botId: botId)])

        case .browserWallFailed(let botId, let runId, let wallAt, let message):
            next.moveWallRequest(botId: botId, runId: runId, wallAt: wallAt, to: .failed(message))
            return ReduceResult(state: next)

        case .loadResumableSessions:
            next.resumableError = nil
            return ReduceResult(state: next, effects: [.fetchResumableSessions])

        case .resumableSessionsLoaded(let sessions):
            next.resumableSessions = sessions
            next.resumableError = nil
            return ReduceResult(state: next)

        case .resumableLoadFailed(let message):
            next.resumableError = message
            return ReduceResult(state: next)

        case .resumeSessionRecovery(let sessionId):
            guard !next.resumableBusySessionIds.contains(sessionId) else {
                return ReduceResult(state: next)
            }
            next.resumableBusySessionIds.insert(sessionId)
            next.resumableError = nil
            next.resumableNotice = nil
            return ReduceResult(state: next, effects: [.postResumeRecovery(sessionId: sessionId)])

        case .sessionRecoveryResumed(let outcome):
            guard outcome.ok else {
                next.resumableBusySessionIds.remove(outcome.sessionId)
                next.resumableNotice = nil
                next.resumableError = "세션 재개 요청을 확인하지 못했습니다."
                return ReduceResult(state: next)
            }
            next.resumableBusySessionIds.remove(outcome.sessionId)
            next.resumableSessions.removeAll { $0.id == outcome.sessionId }
            next.resumableError = nil
            next.resumableNotice = outcome.alreadyQueued
                ? "이미 재개 요청이 대기열에 올라가 있습니다."
                : "중단된 대화를 이어서 실행하도록 요청했습니다."
            return ReduceResult(state: next, effects: [.fetchResumableSessions])

        case .sessionRecoveryFailed(let sessionId, let message):
            next.resumableBusySessionIds.remove(sessionId)
            next.resumableError = message
            return ReduceResult(state: next)

        case .dismissResumableNotice:
            next.resumableNotice = nil
            next.resumableError = nil
            return ReduceResult(state: next)

        case .loadMcpPreview,
             .mcpPreviewLoaded,
             .mcpPreviewFailed,
             .loadBotIntegrations,
             .botIntegrationsLoaded,
             .botIntegrationsFailed,
             .loadBotAutomations,
             .botAutomationsLoaded,
             .botAutomationsFailed,
             .selectBotConversation,
             .loadBotMessages,
             .botMessagesLoaded,
             .botMessagesFailed,
             .observeBotStopTarget,
             .stopBotConversation,
             .botConversationStopAccepted,
             .botConversationStopFailed,
             .botConversationTerminal,
             .deleteBot,
             .botDeleted,
             .botDeleteFailed,
             .clearDeletedBotNotice,
             .createRoom,
             .roomCreated,
             .roomUpserted,
             .roomCreationFailed,
             .clearRoomCreationNotice:
            let effects = Self.reduceBotSecondaryIntent(&next, intent: intent)
            return ReduceResult(state: next, effects: effects)

        case .resetForConnectionChange:
            var reset = BotsState()
            reset.botStopGeneration = next.botStopGeneration &+ 1
            return ReduceResult(state: reset)
        }
    }

    private static func reduceBotSecondaryIntent(
        _ next: inout BotsState,
        intent: BotsIntent
    ) -> [BotsEffect] {
        switch intent {
        case .loadMcpPreview(let projectId, let botId):
            next.mcpPreviewError = nil
            return [.fetchMcpPreview(projectId: projectId, botId: botId)]

        case .mcpPreviewLoaded(let botId, let servers):
            next.mcpPreviewByBotId[botId] = servers
            next.mcpPreviewError = nil
            return []

        case .mcpPreviewFailed(let message):
            next.mcpPreviewError = message
            return []

        case .loadBotIntegrations(let botId):
            next.botIntegrationsError = nil
            return [.fetchBotIntegrations(botId: botId)]

        case .botIntegrationsLoaded(let botId, let items):
            next.botIntegrationsByBotId[botId] = items
            next.botIntegrationsError = nil
            return []

        case .botIntegrationsFailed(let message):
            next.botIntegrationsError = message
            return []

        case .loadBotAutomations(let botId):
            next.automationsError = nil
            return [.fetchBotAutomations(botId: botId)]

        case .botAutomationsLoaded(let botId, let items):
            next.automationsByBotId[botId] = items
            next.automationsError = nil
            return []

        case .botAutomationsFailed(let message):
            next.automationsError = message
            return []

        case .selectBotConversation(let botId, let conversationId):
            let normalized = BotMessageMergePolicy.normalizedId(conversationId)
            let previous = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            if normalized != previous {
                next.chatLoadGenerationByBotId[botId, default: 0] += 1
                next.fetchingChatBotIds.remove(botId)
                next.chatConversationIdByBotId[botId] = normalized
                next.chatMessagesByBotId[botId] = []
                next.chatMessagesErrorByBotId[botId] = nil
                if let live = next.liveStopTargets[botId] {
                    let matchesNext = normalized.map { Self.matchesIdentifier(live.conversationId, $0) } ?? false
                    if !matchesNext {
                        next.liveStopTargets[botId] = nil
                    }
                }
            }
            return []

        case .loadBotMessages(let botId, let conversationId):
            let explicitConv = BotMessageMergePolicy.normalizedId(conversationId)
            let previousConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            if let explicitConv, explicitConv != previousConv {
                next.chatConversationIdByBotId[botId] = explicitConv
                next.chatMessagesByBotId[botId] = []
            }
            let targetConv = explicitConv ?? previousConv
            let generation = (next.chatLoadGenerationByBotId[botId] ?? 0) + 1
            next.chatLoadGenerationByBotId[botId] = generation
            next.fetchingChatBotIds.insert(botId)
            next.chatMessagesErrorByBotId[botId] = nil
            if next.detailErrorBotId == botId {
                next.detailError = nil
                next.detailErrorBotId = nil
            }
            return [.fetchBotMessages(botId: botId, conversationId: targetConv, generation: generation)]

        case .botMessagesLoaded(let botId, let requestedConversationId, let generation, let thread):
            if let generation, generation != next.chatLoadGenerationByBotId[botId] {
                return []
            }
            next.fetchingChatBotIds.remove(botId)
            let activeBotId = next.selectedBotId ?? botId
            guard let merged = BotMessageMergePolicy.applyPage(
                activeBotId: activeBotId,
                activeConversationId: next.chatConversationIdByBotId[botId],
                requestBotId: botId,
                requestConversationId: requestedConversationId,
                response: thread,
                existingMessages: next.chatMessagesByBotId[botId] ?? []
            ) else {
                return []
            }
            next.chatMessagesErrorByBotId[botId] = nil
            if next.detailErrorBotId == botId {
                next.detailError = nil
                next.detailErrorBotId = nil
            }
            next.chatConversationIdByBotId[botId] = merged.conversationId
            next.chatMessagesByBotId[botId] = merged.messages
            next.chatLoadsByBotId[botId, default: 0] += 1
            Self.clearTerminalStops(in: &next, botId: botId, messages: merged.messages)
            return []

        case .botMessagesFailed(let botId, let requestedConversationId, let generation, let message, let isNotFound):
            if let generation, generation != next.chatLoadGenerationByBotId[botId] {
                return []
            }
            next.fetchingChatBotIds.remove(botId)
            if let selectedBotId = next.selectedBotId, selectedBotId != botId {
                return []
            }
            let activeConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[botId])
            let reqConv = BotMessageMergePolicy.normalizedId(requestedConversationId)
            if reqConv != nil && activeConv != nil && reqConv != activeConv {
                return []
            }
            next.chatMessagesErrorByBotId[botId] = message
            if isNotFound {
                if next.chatMessagesByBotId[botId] == nil {
                    next.chatMessagesByBotId[botId] = []
                }
                if next.detailErrorBotId == botId {
                    next.detailError = nil
                    next.detailErrorBotId = nil
                }
            } else {
                next.detailError = message
                next.detailErrorBotId = botId
            }
            return []

        case .observeBotStopTarget(let target):
            return Self.reduceObserveBotStopTarget(&next, target: target)

        case .stopBotConversation(let target):
            return Self.reduceStopBotConversation(&next, target: target)

        case .botConversationStopAccepted(let key, let requestId):
            return Self.reduceBotConversationStopAccepted(&next, key: key, requestId: requestId)

        case .botConversationStopFailed(let key, let requestId, let message):
            return Self.reduceBotConversationStopFailed(&next, key: key, requestId: requestId, message: message)

        case .botConversationTerminal(let event):
            return Self.reduceBotConversationTerminal(&next, event: event)

        case .deleteBot(let botId):
            guard !next.deletingBotIds.contains(botId) else {
                return []
            }
            next.deletingBotIds.insert(botId)
            next.botDeleteError = nil
            return [.deleteBot(botId: botId)]

        case .botDeleted(let botId):
            next.deletingBotIds.remove(botId)
            next.botDeleteError = nil
            next.bots.removeAll { $0.id == botId }
            next.queuedRunIds[botId] = nil
            next.botModels[botId] = nil
            next.sendingPromptBotIds.remove(botId)
            next.sentPromptCounts[botId] = nil
            next.promptErrors[botId] = nil
            next.routinesByBotId[botId] = nil
            next.browserCapabilitiesByBotId[botId] = nil
            next.browserWallRequestByBotId[botId] = nil
            next.mcpPreviewByBotId[botId] = nil
            next.botIntegrationsByBotId[botId] = nil
            next.automationsByBotId[botId] = nil
            next.chatMessagesByBotId[botId] = nil
            next.chatConversationIdByBotId[botId] = nil
            next.chatLoadGenerationByBotId[botId] = nil
            next.fetchingChatBotIds.remove(botId)
            next.chatMessagesErrorByBotId[botId] = nil
            next.draftsByBotId[botId] = nil
            next.pendingSubmissionsByBotId[botId] = nil
            next.pendingQuotedDraftsByBotId.removeValue(forKey: botId)
            next.liveStopTargets[botId] = nil
            next.conversationStops = next.conversationStops.filter {
                !Self.matchesIdentifier($0.key.target.botId, botId)
            }
            if next.detailErrorBotId == botId {
                next.detailError = nil
                next.detailErrorBotId = nil
            }
            next.workflowRuns.removeAll { $0.botId == botId }
            if next.selectedBotId == botId {
                next.selectedBotId = nil
                next.deliverables = []
            }
            next.lastDeletedBotId = botId
            return []

        case .botDeleteFailed(let botId, let message):
            next.deletingBotIds.remove(botId)
            next.botDeleteError = message
            return []

        case .clearDeletedBotNotice:
            next.lastDeletedBotId = nil
            next.botDeleteError = nil
            return []

        case .createRoom(let name, let mode, let botIds, let maxHops, let coordinatorBotId, let starterPrompt):
            guard !next.isCreatingRoom else {
                return []
            }
            next.isCreatingRoom = true
            next.roomActionError = nil
            next.lastCreatedRoom = nil
            return [
                .createRoom(
                    name: name,
                    mode: mode,
                    botIds: botIds,
                    maxHops: maxHops,
                    coordinatorBotId: coordinatorBotId,
                    starterPrompt: starterPrompt
                )
            ]

        case .roomCreated(let room):
            next.isCreatingRoom = false
            next.roomActionError = nil
            if let idx = next.rooms.firstIndex(where: { $0.id == room.id }) {
                next.rooms[idx] = room
            } else {
                next.rooms.insert(room, at: 0)
            }
            next.lastCreatedRoom = room
            return []

        case .roomUpserted(let room):
            if let idx = next.rooms.firstIndex(where: { $0.id == room.id }) {
                next.rooms[idx] = room
            } else {
                next.rooms.insert(room, at: 0)
            }
            return []

        case .roomCreationFailed(let message):
            next.isCreatingRoom = false
            next.roomActionError = message
            return []

        case .clearRoomCreationNotice:
            next.lastCreatedRoom = nil
            next.roomActionError = nil
            return []

        default:
            return []
        }
    }

    private static func matchesIdentifier(_ lhs: String, _ rhs: String) -> Bool {
        lhs.utf8.elementsEqual(rhs.utf8)
    }

    private static func normalizedStopTarget(_ target: BotStopTarget) -> BotStopTarget? {
        guard let botId = BotMessageMergePolicy.normalizedId(target.botId),
              let conversationId = BotMessageMergePolicy.normalizedId(target.conversationId),
              let messageId = BotMessageMergePolicy.normalizedId(target.messageId) else {
            return nil
        }
        return BotStopTarget(botId: botId, conversationId: conversationId, messageId: messageId)
    }

    private static func reduceObserveBotStopTarget(
        _ next: inout BotsState,
        target: BotStopTarget
    ) -> [BotsEffect] {
        guard let normalizedTarget = normalizedStopTarget(target) else {
            return []
        }
        if let activeConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[normalizedTarget.botId]),
           !matchesIdentifier(activeConv, normalizedTarget.conversationId) {
            return []
        }
        if let existing = next.chatMessagesByBotId[normalizedTarget.botId]?.first(where: {
            matchesIdentifier($0.conversationId, normalizedTarget.conversationId)
                && matchesIdentifier($0.messageId, normalizedTarget.messageId)
        }),
           BotMessageMergePolicy.isTerminalMessage(existing) {
            clearStopRecord(
                in: &next,
                botId: normalizedTarget.botId,
                conversationId: normalizedTarget.conversationId,
                messageId: normalizedTarget.messageId
            )
            return []
        }
        next.liveStopTargets[normalizedTarget.botId] = normalizedTarget
        return []
    }

    private static func reduceStopBotConversation(
        _ next: inout BotsState,
        target: BotStopTarget
    ) -> [BotsEffect] {
        guard let normalizedTarget = normalizedStopTarget(target) else {
            return []
        }
        if let activeConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[normalizedTarget.botId]),
           !matchesIdentifier(activeConv, normalizedTarget.conversationId) {
            return []
        }
        let existingMessage = (next.chatMessagesByBotId[normalizedTarget.botId] ?? []).first {
            matchesIdentifier($0.conversationId, normalizedTarget.conversationId)
                && matchesIdentifier($0.messageId, normalizedTarget.messageId)
        }
        if let existingMessage, BotMessageMergePolicy.isTerminalMessage(existingMessage) {
            clearStopRecord(
                in: &next,
                botId: normalizedTarget.botId,
                conversationId: normalizedTarget.conversationId,
                messageId: normalizedTarget.messageId
            )
            return []
        }
        let matchesLiveTarget = next.liveStopTargets[normalizedTarget.botId].map {
            matchesIdentifier($0.botId, normalizedTarget.botId)
                && matchesIdentifier($0.conversationId, normalizedTarget.conversationId)
                && matchesIdentifier($0.messageId, normalizedTarget.messageId)
        } ?? false
        let hasActiveMessage = existingMessage.map {
            $0.role == .assistant && $0.phase.isInProgress && !BotMessageMergePolicy.isTerminalMessage($0)
        } ?? false
        guard matchesLiveTarget || hasActiveMessage else {
            return []
        }
        let key = BotStopKey(generation: next.botStopGeneration, target: normalizedTarget)
        if let existing = next.conversationStops[key], existing.phase.isInProgress {
            return []
        }
        next.nextBotStopRequestId &+= 1
        let requestId = next.nextBotStopRequestId
        next.conversationStops[key] = BotStopRecord(requestId: requestId, phase: .inFlight)
        return [.postBotConversationStop(key: key, requestId: requestId)]
    }

    private static func reduceBotConversationStopAccepted(
        _ next: inout BotsState,
        key: BotStopKey,
        requestId: Int
    ) -> [BotsEffect] {
        guard key.generation == next.botStopGeneration,
              let existing = next.conversationStops[key],
              existing.requestId == requestId else {
            return []
        }
        next.conversationStops[key] = BotStopRecord(requestId: requestId, phase: .requested)
        let matchesSelectedBot = next.selectedBotId.map {
            matchesIdentifier($0, key.target.botId)
        } ?? true
        let matchesActiveConv = BotMessageMergePolicy.normalizedId(next.chatConversationIdByBotId[key.target.botId]).map {
            matchesIdentifier($0, key.target.conversationId)
        } ?? false
        guard matchesSelectedBot && matchesActiveConv else {
            return []
        }
        let generation = (next.chatLoadGenerationByBotId[key.target.botId] ?? 0) + 1
        next.chatLoadGenerationByBotId[key.target.botId] = generation
        next.fetchingChatBotIds.insert(key.target.botId)
        return [
            .fetchBotMessages(
                botId: key.target.botId,
                conversationId: key.target.conversationId,
                generation: generation
            )
        ]
    }

    private static func reduceBotConversationStopFailed(
        _ next: inout BotsState,
        key: BotStopKey,
        requestId: Int,
        message: String
    ) -> [BotsEffect] {
        guard key.generation == next.botStopGeneration,
              let existing = next.conversationStops[key],
              existing.requestId == requestId else {
            return []
        }
        next.conversationStops[key] = BotStopRecord(requestId: requestId, phase: .unconfirmed(message))
        return []
    }

    private static func reduceBotConversationTerminal(
        _ next: inout BotsState,
        event: BotChatMessageEvent
    ) -> [BotsEffect] {
        guard BotMessageMergePolicy.isTerminalEvent(event),
              let botId = BotMessageMergePolicy.normalizedId(event.botId),
              let conversationId = BotMessageMergePolicy.normalizedId(event.conversationId),
              let messageId = BotMessageMergePolicy.normalizedId(event.messageId) else {
            return []
        }
        clearStopRecord(
            in: &next,
            botId: botId,
            conversationId: conversationId,
            messageId: messageId
        )
        return []
    }

    private static func clearStopRecord(
        in state: inout BotsState,
        botId: String,
        conversationId: String,
        messageId: String
    ) {
        state.conversationStops = state.conversationStops.filter { entry in
            !(matchesIdentifier(entry.key.target.botId, botId)
                && matchesIdentifier(entry.key.target.conversationId, conversationId)
                && matchesIdentifier(entry.key.target.messageId, messageId))
        }
        if let live = state.liveStopTargets[botId],
           matchesIdentifier(live.conversationId, conversationId),
           matchesIdentifier(live.messageId, messageId) {
            state.liveStopTargets[botId] = nil
        }
    }

    private static func clearTerminalStops(
        in state: inout BotsState,
        botId: String,
        messages: [BotChatMessage]
    ) {
        for message in messages where BotMessageMergePolicy.isTerminalMessage(message) {
            guard let messageId = BotMessageMergePolicy.normalizedId(message.messageId),
                  let conversationId = BotMessageMergePolicy.normalizedId(message.conversationId) else {
                continue
            }
            clearStopRecord(
                in: &state,
                botId: botId,
                conversationId: conversationId,
                messageId: messageId
            )
        }
    }

    private static func quotedBotDraft(
        prompt: String,
        originalDraft: String
    ) -> PendingQuotedBotDraft? {
        let trimmedOriginal = originalDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let candidateBlock: String
        if trimmedOriginal.isEmpty {
            candidateBlock = prompt
        } else {
            let suffix = "\n\n\(trimmedOriginal)"
            guard prompt.hasSuffix(suffix) else { return nil }
            candidateBlock = String(prompt.dropLast(suffix.count))
        }
        guard !candidateBlock.isEmpty else { return nil }
        let lines = candidateBlock.split(separator: "\n", omittingEmptySubsequences: false)
        guard lines.allSatisfy({ $0.hasPrefix("> ") }) else { return nil }
        return PendingQuotedBotDraft(originalDraft: originalDraft, quoteBlock: candidateBlock)
    }

    private static func restoreFailedQuotedBotDraft(in state: inout BotsState, botId: String) {
        guard let quoted = state.pendingQuotedDraftsByBotId.removeValue(forKey: botId) else {
            return
        }
        var cached = state.draftsByBotId[botId] ?? .empty
        let currentText = cached.text
        let trimmedCurrent = currentText.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedOriginal = quoted.originalDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        if currentText == quoted.originalDraft || (!trimmedOriginal.isEmpty && trimmedCurrent == trimmedOriginal) {
            cached.text = trimmedOriginal.isEmpty ? quoted.quoteBlock : "\(quoted.quoteBlock)\n\n\(trimmedOriginal)"
        } else if trimmedCurrent.isEmpty {
            cached.text = quoted.quoteBlock
        } else if !currentText.contains(quoted.quoteBlock) {
            cached.text = "\(quoted.quoteBlock)\n\n\(currentText)"
        } else {
            return
        }
        if cached.hasDraftState {
            state.draftsByBotId[botId] = cached
        } else {
            state.draftsByBotId.removeValue(forKey: botId)
        }
    }

    private static func reconcileSubmittedBotDraft(in state: inout BotsState, botId: String) {
        let quoted = state.pendingQuotedDraftsByBotId.removeValue(forKey: botId)
        guard let pending = state.pendingSubmissionsByBotId.removeValue(forKey: botId) else {
            return
        }
        if let sentRef = pending.materialRef, state.attachedMaterialByBotId[botId]?.ref == sentRef {
            state.attachedMaterialByBotId.removeValue(forKey: botId)
            state.materialRefusalByBotId.removeValue(forKey: botId)
        }
        guard let cached = state.draftsByBotId[botId] else {
            return
        }
        var reconciled = pending.reconciling(cached)
        if let quoted, reconciled.text == cached.text {
            let trimmedCurrent = cached.text.trimmingCharacters(in: .whitespacesAndNewlines)
            let trimmedOriginal = quoted.originalDraft.trimmingCharacters(in: .whitespacesAndNewlines)
            if cached.text == quoted.originalDraft
                || (!trimmedOriginal.isEmpty && trimmedCurrent == trimmedOriginal) {
                reconciled.text = ""
            }
        }
        if reconciled.hasDraftState {
            state.draftsByBotId[botId] = reconciled
        } else {
            state.draftsByBotId.removeValue(forKey: botId)
        }
    }

    public static func filterMessages(
        _ messages: [BotChatMessage],
        forConversationId activeConversationId: String?
    ) -> [BotChatMessage] {
        BotMessageMergePolicy.filterMessages(messages, conversationId: activeConversationId)
    }

    public static func mergeBotChatMessages(
        existing: [BotChatMessage],
        incoming: [BotChatMessage]
    ) -> [BotChatMessage] {
        BotMessageMergePolicy.mergeMessages(existing: existing, incoming: incoming)
    }
}

public struct PendingOrchestratorPrompt: Sendable, Equatable {
    public let sendToken: Int
    public let sessionId: String?
    public let serverItemId: String?
    public let serverTurnId: String?
    public let clientMessageId: String?
    public let baselineCount: Int
    public let rawText: String
    public let attachments: [SessionMessageAttachment]
    public let message: OrchestratorMessage

    public init(
        sendToken: Int,
        sessionId: String? = nil,
        serverItemId: String? = nil,
        serverTurnId: String? = nil,
        clientMessageId: String? = nil,
        baselineCount: Int,
        rawText: String? = nil,
        attachments: [SessionMessageAttachment] = [],
        message: OrchestratorMessage
    ) {
        self.sendToken = sendToken
        self.sessionId = sessionId
        self.serverItemId = serverItemId
        self.serverTurnId = serverTurnId
        self.clientMessageId = clientMessageId
        self.baselineCount = baselineCount
        self.rawText = rawText ?? message.rawText
        self.attachments = attachments
        self.message = message
    }

    public func withServerReceipt(
        sessionId: String?,
        itemId: String?,
        turnId: String?,
        clientMessageId: String?
    ) -> PendingOrchestratorPrompt {
        let moved = self.sessionId != nil && (Self.nonEmpty(sessionId) ?? self.sessionId) != self.sessionId
        return PendingOrchestratorPrompt(
            sendToken: sendToken,
            sessionId: Self.nonEmpty(sessionId) ?? self.sessionId,
            serverItemId: Self.nonEmpty(itemId) ?? self.serverItemId,
            serverTurnId: Self.nonEmpty(turnId) ?? self.serverTurnId,
            clientMessageId: Self.nonEmpty(clientMessageId) ?? self.clientMessageId,
            baselineCount: moved ? 0 : baselineCount,
            rawText: rawText,
            attachments: attachments,
            message: message
        )
    }

    public func withBaselineCount(_ nextBaselineCount: Int) -> PendingOrchestratorPrompt {
        PendingOrchestratorPrompt(
            sendToken: sendToken,
            sessionId: sessionId,
            serverItemId: serverItemId,
            serverTurnId: serverTurnId,
            clientMessageId: clientMessageId,
            baselineCount: max(0, nextBaselineCount),
            rawText: rawText,
            attachments: attachments,
            message: message
        )
    }

    private static func nonEmpty(_ value: String?) -> String? {
        let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines)
        return (trimmed?.isEmpty == false) ? trimmed : nil
    }
}

public enum OrchestratorErrorKind: Sendable, Equatable {
    case load
    case send
}

public struct OrchestratorState: Sendable, Equatable {
    public var sessionId: String?
    public var sessionStatus: String?
    public var currentProvider: String?
    public var currentAccountId: String?
    public var currentHostLoginInUse: Bool
    public var currentModel: String?
    public var currentAutonomy: SessionAutonomy?
    public var selectedModel: ComposerModel?
    public var selectedProjectId: String?
    public var selectedProjectName: String?
    public var needsTargetReselection: Bool
    public var pickedHomeBot: RoomMentionParser.MentionCandidate?
    public var projectRequestState: HomeProjectRequestUiState
    public var messages: [OrchestratorMessage]
    public var persistedMessages: [OrchestratorMessage]
    public var pendingMessages: [PendingOrchestratorPrompt]
    public var composerText: String
    public var attachments: [ChatAttachmentDraft]
    public var pendingSentAttachments: [ChatAttachmentDraft]
    public var pendingSentRawText: String?
    public var attachedMaterial: AttachedMaterialDraft?
    public var pendingSentMaterialRef: MaterialRef?
    public var materialSendRefusal: MaterialSendRefusalKind?
    public var draftsByTarget: TargetDraftStore
    public var pendingStarterPrompt: String?
    public var starterUndo: StarterDraftUndoSnapshot?
    public var cursorEndRequestToken: Int
    public var isLoading: Bool
    public var isFetching: Bool
    public var loadGeneration: Int
    public var isSending: Bool
    public var isInterrupting: Bool
    public var isAwaitingReply: Bool
    public var activeSendToken: Int?
    public var activeSendIsChoice: Bool
    public var activeSendDefaultReset: Bool
    public var pendingChoiceBlockId: String?
    public var submittedChoiceBlockIds: Set<String>
    public var confirmedChoiceCount: Int
    public var nextSendToken: Int
    public var errorMessage: String?
    public var errorKind: OrchestratorErrorKind = .send

    public var errorTitleKo: String {
        switch errorKind {
        case .load: return "대화를 불러오지 못했습니다"
        case .send: return "지시를 보내지 못했습니다"
        }
    }

    public init(
        sessionId: String? = nil,
        sessionStatus: String? = nil,
        currentProvider: String? = nil,
        currentAccountId: String? = nil,
        currentHostLoginInUse: Bool = false,
        currentModel: String? = nil,
        currentAutonomy: SessionAutonomy? = nil,
        selectedModel: ComposerModel? = nil,
        selectedProjectId: String? = nil,
        selectedProjectName: String? = nil,
        needsTargetReselection: Bool = false,
        projectRequestState: HomeProjectRequestUiState = .idle,
        messages: [OrchestratorMessage] = [],
        persistedMessages: [OrchestratorMessage]? = nil,
        pendingMessages: [PendingOrchestratorPrompt] = [],
        composerText: String = "",
        attachments: [ChatAttachmentDraft] = [],
        pendingSentAttachments: [ChatAttachmentDraft] = [],
        pendingSentRawText: String? = nil,
        attachedMaterial: AttachedMaterialDraft? = nil,
        pendingSentMaterialRef: MaterialRef? = nil,
        materialSendRefusal: MaterialSendRefusalKind? = nil,
        draftsByTarget: TargetDraftStore = TargetDraftStore(),
        pendingStarterPrompt: String? = nil,
        starterUndo: StarterDraftUndoSnapshot? = nil,
        cursorEndRequestToken: Int = 0,
        isLoading: Bool = false,
        isFetching: Bool = false,
        loadGeneration: Int = 0,
        isSending: Bool = false,
        isInterrupting: Bool = false,
        isAwaitingReply: Bool = false,
        activeSendToken: Int? = nil,
        activeSendIsChoice: Bool = false,
        activeSendDefaultReset: Bool = false,
        pendingChoiceBlockId: String? = nil,
        submittedChoiceBlockIds: Set<String> = [],
        confirmedChoiceCount: Int = 0,
        nextSendToken: Int = 0,
        errorMessage: String? = nil
    ) {
        self.sessionId = sessionId
        self.sessionStatus = sessionStatus
        self.currentProvider = currentProvider
        self.currentAccountId = currentAccountId
        self.currentHostLoginInUse = currentHostLoginInUse
        self.currentModel = currentModel
        self.currentAutonomy = currentAutonomy
        self.selectedModel = selectedModel
        self.selectedProjectId = selectedProjectId
        self.selectedProjectName = selectedProjectName
        self.needsTargetReselection = needsTargetReselection
        self.projectRequestState = projectRequestState
        self.messages = messages
        self.persistedMessages = persistedMessages ?? messages
        self.pendingMessages = pendingMessages
        self.composerText = composerText
        self.attachments = attachments
        self.pendingSentAttachments = pendingSentAttachments
        self.pendingSentRawText = pendingSentRawText
        self.attachedMaterial = attachedMaterial
        self.pendingSentMaterialRef = pendingSentMaterialRef
        self.materialSendRefusal = materialSendRefusal
        self.draftsByTarget = draftsByTarget
        self.pendingStarterPrompt = pendingStarterPrompt
        self.starterUndo = starterUndo
        self.cursorEndRequestToken = cursorEndRequestToken
        self.isLoading = isLoading
        self.isFetching = isFetching
        self.loadGeneration = loadGeneration
        self.isSending = isSending
        self.isInterrupting = isInterrupting
        self.isAwaitingReply = isAwaitingReply
        self.activeSendToken = activeSendToken
        self.activeSendIsChoice = activeSendIsChoice
        self.activeSendDefaultReset = activeSendDefaultReset
        self.pendingChoiceBlockId = pendingChoiceBlockId
        self.submittedChoiceBlockIds = submittedChoiceBlockIds
        self.confirmedChoiceCount = confirmedChoiceCount
        self.nextSendToken = nextSendToken
        self.errorMessage = errorMessage
    }

    public var activeDraftTarget: HomeDraftTargetKey {
        HomeDraftTargetKey.forHomeSelection(projectId: selectedProjectId)
    }

    public var currentDraftSnapshot: ComposerDraftSnapshot {
        ComposerDraftSnapshot(
            text: composerText,
            attachments: attachments,
            attachedMaterial: attachedMaterial
        )
    }

    public var canUndoStarter: Bool {
        starterUndo?.canUndo(currentTarget: activeDraftTarget, currentDraft: currentDraftSnapshot) == true
    }

    public var pendingStarterConfirmation: StarterDraftConfirmation? {
        guard let pendingStarterPrompt else { return nil }
        return StarterDraftConfirmation(
            pendingPrompt: pendingStarterPrompt,
            previewText: HomeStarterDraftEngine.previewText(for: composerText),
            hasText: !composerText.isEmpty,
            attachmentCount: attachments.count
        )
    }

    public var isActiveTurn: Bool {
        ProjectSessionSummary.isActiveTurnStatus(sessionStatus)
    }

    public var showsThinkingIndicator: Bool {
        isSending || isAwaitingReply || isActiveTurn
    }

    public static func latestChoiceMessageId(in messages: [OrchestratorMessage]) -> String? {
        guard let offset = messages.lastIndex(where: { $0.role == .orchestrator && $0.turnState.isSent }) else {
            return nil
        }
        guard !messages[(offset + 1)...].contains(where: { $0.role == .user && $0.turnState.isSent }) else {
            return nil
        }
        return messages[offset].id
    }
}

public enum OrchestratorIntent: Sendable, Equatable {
    case load
    case refresh
    case sessionLoaded(ProjectSessionDetail, generation: Int)
    case loadFailed(String, generation: Int)
    case selectModel(ComposerModel?)
    case selectProjectTarget(id: String?, name: String?)
    case syncAvailableProjects([ProjectSummary])
    case updateComposer(String, pickedBot: RoomMentionParser.MentionCandidate? = nil)
    case updateAttachments([ChatAttachmentDraft])
    case attachMaterial(AttachedMaterialDraft)
    case clearAttachedMaterial
    case dismissMaterialRefusal
    case reportAttachmentError(String)
    case requestStarterPrompt(String)
    case applyPendingStarter(StarterApplyMode)
    case cancelPendingStarter
    case undoStarterDraft
    case submitPrompt
    case submitChoice(String, blockId: String? = nil)
    case promptAccepted(
        sessionId: String?,
        status: String?,
        sentText: String,
        sendToken: Int,
        turnId: String? = nil,
        itemId: String? = nil,
        clientMessageId: String? = nil
    )
    case sendFailed(message: String, sentText: String, sendToken: Int, refusal: MaterialSendRefusalKind? = nil)
    case projectRequestResolved(HomeProjectRequestResult, content: String, fallbackTargetName: String, sendToken: Int)
    case projectRequestFailed(targetLabel: String, rawInput: String, content: String, message: String, sendToken: Int, refusal: MaterialSendRefusalKind? = nil)
    case confirmProjectCandidate(HomeProjectCandidate)
    case projectCandidateConfirmed(HomeProjectRequestResult, chosenProjectName: String, bindingId: String)
    case projectCandidateConfirmFailed(bindingId: String, message: String)
    case dismissProjectRequestCard
    case resetForConnectionChange
}

public enum OrchestratorEffect: Sendable, Equatable {
    case fetchSession(knownSessionId: String?, resolveSession: Bool, generation: Int)
    case sendPrompt(
        text: String,
        attachments: [ChatAttachmentDraft] = [],
        model: ComposerModel?,
        sendToken: Int,
        materialRef: MaterialRef? = nil
    )
    case sendHomeProjectRequest(input: HomeProjectRequestInput, rawInput: String, fallbackTargetName: String, sendToken: Int)
    case confirmHomeProjectRequest(bindingId: String, input: ConfirmHomeProjectRequestInput, chosenProjectName: String)
}

public struct OrchestratorReducer: MviReducer {
    public init() {}

    public func reduce(
        state: OrchestratorState,
        intent: OrchestratorIntent
    ) -> ReduceResult<OrchestratorState, OrchestratorEffect> {
        var next = state
        switch intent {
        case .load:
            next.loadGeneration += 1
            next.isFetching = true
            next.isLoading = next.messages.isEmpty
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.fetchSession(knownSessionId: next.sessionId, resolveSession: true, generation: next.loadGeneration)]
            )

        case .refresh:
            guard !next.isFetching else { return ReduceResult(state: next) }
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(
                state: next,
                effects: [.fetchSession(knownSessionId: next.sessionId, resolveSession: next.sessionId == nil, generation: next.loadGeneration)]
            )

        case .sessionLoaded(let detail, let generation):
            guard generation == next.loadGeneration else { return ReduceResult(state: next) }
            next.isFetching = false
            next.isLoading = false
            next.errorMessage = nil
            let sessionChanged = next.sessionId != nil && next.sessionId != detail.session.id
            next.sessionId = detail.session.id
            next.sessionStatus = detail.session.status
            next.currentProvider = detail.session.provider
            next.currentAccountId = detail.session.accountId
            let hasAccountId = detail.session.accountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            let hasProvider = detail.session.provider?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            next.currentHostLoginInUse = detail.session.hostLoginInUse && !hasAccountId && hasProvider
            next.currentModel = detail.session.model
            next.currentAutonomy = detail.session.autonomy
            if next.selectedModel?.isDefaultReset == true {
                if sessionChanged {
                    next.selectedModel = nil
                } else if let provider = detail.session.provider?.trimmingCharacters(in: .whitespacesAndNewlines),
                          !provider.isEmpty,
                          provider != next.selectedModel?.provider {
                    next.selectedModel = ComposerModel.defaultReset(provider: provider)
                }
            }

            let persisted = detail.messages.map { message in
                let role: OrchestratorMessage.Role
                switch message.role {
                case .user: role = .user
                case .assistant: role = .orchestrator
                case .system, .tool: role = .system
                }
                return OrchestratorMessage(
                    id: message.id,
                    turnId: message.turnId,
                    clientMessageId: message.clientMessageId,
                    role: role,
                    text: message.content,
                    rawText: message.rawText,
                    attachments: message.attachments,
                    timestamp: message.createdAt ?? Date.distantPast,
                    isError: message.isError,
                    genuiBlocksJson: message.genuiBlocksJson,
                    turnState: message.turnState,
                    hasAttachments: message.hasAttachments
                )
            }
            next.persistedMessages = persisted
            next.pendingMessages = Self.unresolvedPending(
                next.pendingMessages,
                persisted: persisted,
                loadedSessionId: detail.session.id
            )
            let visiblePending = Self.pendingMessagesForSession(detail.session.id, in: next.pendingMessages)
            next.messages = persisted + visiblePending.map(\.message)
            if !next.isSending && !next.isActiveTurn && visiblePending.isEmpty {
                next.isAwaitingReply = false
            }
            return ReduceResult(state: next)

        case .loadFailed(let message, let generation):
            guard generation == next.loadGeneration else { return ReduceResult(state: next) }
            next.isFetching = false
            next.isLoading = false
            next.errorKind = .load
            next.errorMessage = message
            return ReduceResult(state: next)

        case .selectModel(let model):
            next.selectedModel = model
            return ReduceResult(state: next)

        case .selectProjectTarget(let id, let name):
            guard !next.isSending else { return ReduceResult(state: next) }
            let previousTarget = next.activeDraftTarget
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: previousTarget)
            let cleanId = id?.trimmingCharacters(in: .whitespacesAndNewlines)
            if let cleanId, !cleanId.isEmpty {
                next.selectedProjectId = cleanId
                let cleanName = name?.trimmingCharacters(in: .whitespacesAndNewlines)
                next.selectedProjectName = (cleanName?.isEmpty == false) ? cleanName : cleanId
            } else {
                next.selectedProjectId = nil
                next.selectedProjectName = nil
            }
            next.needsTargetReselection = false
            next.errorMessage = nil
            let nextTarget = next.activeDraftTarget
            if nextTarget != previousTarget {
                let restored = next.draftsByTarget.draft(for: nextTarget)
                next.composerText = restored.text
                next.attachments = restored.attachments
                next.attachedMaterial = restored.attachedMaterial
                next.materialSendRefusal = nil
                next.pendingStarterPrompt = nil
            }
            return ReduceResult(state: next)

        case .syncAvailableProjects(let projects):
            guard !next.isSending, let selectedId = next.selectedProjectId else {
                return ReduceResult(state: next)
            }
            if let matched = projects.first(where: { $0.id == selectedId }) {
                next.selectedProjectName = matched.name
                next.needsTargetReselection = false
            } else if !next.currentDraftSnapshot.hasContent && next.attachedMaterial == nil {
                next.draftsByTarget.clear(for: next.activeDraftTarget)
                next.selectedProjectId = nil
                next.selectedProjectName = nil
                next.needsTargetReselection = false
                let restored = next.draftsByTarget.draft(for: .home)
                next.composerText = restored.text
                next.attachments = restored.attachments
                next.attachedMaterial = restored.attachedMaterial
                next.materialSendRefusal = nil
                next.pendingStarterPrompt = nil
            } else {
                next.needsTargetReselection = true
                next.errorMessage = "선택한 프로젝트가 목록에 없습니다. 받는 곳을 다시 선택하세요."
            }
            return ReduceResult(state: next)

        case .updateComposer(let value, let pickedBot):
            next.composerText = value
            if next.selectedProjectId == nil {
                if let pickedBot {
                    next.pickedHomeBot = pickedBot
                } else if let selected = next.pickedHomeBot, !RoomMentionParser.containsMention(slug: selected.slug, in: value) {
                    next.pickedHomeBot = nil
                }
            }
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            if next.starterUndo != nil && !next.canUndoStarter {
                next.starterUndo = nil
            }
            return ReduceResult(state: next)

        case .updateAttachments(let items):
            next.attachments = items
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            next.errorMessage = nil
            if next.starterUndo != nil && !next.canUndoStarter {
                next.starterUndo = nil
            }
            return ReduceResult(state: next)

        case .attachMaterial(let material):
            next.attachedMaterial = material
            next.materialSendRefusal = nil
            next.errorMessage = nil
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            return ReduceResult(state: next)

        case .clearAttachedMaterial:
            next.attachedMaterial = nil
            next.materialSendRefusal = nil
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            return ReduceResult(state: next)

        case .dismissMaterialRefusal:
            next.materialSendRefusal = nil
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .reportAttachmentError(let message):
            next.errorMessage = message
            return ReduceResult(state: next)

        case .requestStarterPrompt(let prompt):
            guard !next.isSending else { return ReduceResult(state: next) }
            let resolution = HomeStarterDraftEngine.evaluateTap(
                prompt: prompt,
                target: next.activeDraftTarget,
                currentDraft: next.currentDraftSnapshot,
                legacyAutoSendPreference: false
            )
            switch resolution {
            case .applied(let application):
                next.composerText = application.nextDraft.text
                next.attachments = application.nextDraft.attachments
                next.draftsByTarget.setDraft(application.nextDraft, for: next.activeDraftTarget)
                next.pendingStarterPrompt = nil
                next.starterUndo = application.undo
                next.cursorEndRequestToken += 1
            case .needsConfirmation(let confirmation):
                next.pendingStarterPrompt = confirmation.pendingPrompt
            }
            return ReduceResult(state: next)

        case .applyPendingStarter(let mode):
            guard !next.isSending, let prompt = next.pendingStarterPrompt else {
                return ReduceResult(state: next)
            }
            let application = HomeStarterDraftEngine.confirm(
                mode: mode,
                prompt: prompt,
                target: next.activeDraftTarget,
                currentDraft: next.currentDraftSnapshot
            )
            next.composerText = application.nextDraft.text
            next.attachments = application.nextDraft.attachments
            next.draftsByTarget.setDraft(application.nextDraft, for: next.activeDraftTarget)
            next.pendingStarterPrompt = nil
            next.starterUndo = application.undo
            next.cursorEndRequestToken += 1
            return ReduceResult(state: next)

        case .cancelPendingStarter:
            next.pendingStarterPrompt = nil
            return ReduceResult(state: next)

        case .undoStarterDraft:
            guard !next.isSending,
                  let snapshot = next.starterUndo,
                  let restored = HomeStarterDraftEngine.undo(
                    snapshot: snapshot,
                    target: next.activeDraftTarget,
                    currentDraft: next.currentDraftSnapshot
                  ) else {
                return ReduceResult(state: next)
            }
            next.composerText = restored.restoredDraft.text
            next.attachments = restored.restoredDraft.attachments
            next.draftsByTarget.setDraft(restored.restoredDraft, for: next.activeDraftTarget)
            next.starterUndo = nil
            next.cursorEndRequestToken += 1
            return ReduceResult(state: next)

        case .submitChoice(let text, let blockId):
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, !next.isSending, !next.showsThinkingIndicator else {
                return ReduceResult(state: next)
            }
            next.nextSendToken += 1
            let token = next.nextSendToken
            next.activeSendToken = token
            next.activeSendIsChoice = true
            next.activeSendDefaultReset = next.selectedModel?.isDefaultReset == true
            next.pendingChoiceBlockId = blockId
            next.pendingSentAttachments = []
            next.pendingSentRawText = nil
            next.pendingSentMaterialRef = nil
            let baseline = next.persistedMessages.count
                + Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages).count
            let pending = PendingOrchestratorPrompt(
                sendToken: token,
                sessionId: next.sessionId,
                baselineCount: baseline,
                rawText: trimmed,
                attachments: [],
                message: OrchestratorMessage(
                    id: "pending-\(token)",
                    role: .user,
                    text: trimmed,
                    rawText: trimmed,
                    attachments: [],
                    timestamp: Date()
                )
            )
            next.pendingMessages.append(pending)
            next.messages = next.persistedMessages
                + Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages).map(\.message)
            next.isSending = true
            next.isAwaitingReply = true
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.sendPrompt(text: trimmed, attachments: [], model: next.selectedModel, sendToken: token)]
            )

        case .submitPrompt:
            guard !next.isSending else { return ReduceResult(state: next) }
            if next.needsTargetReselection {
                next.errorKind = .send
                next.errorMessage = "선택한 프로젝트가 목록에 없습니다. 받는 곳을 다시 선택하세요."
                return ReduceResult(state: next)
            }
            let rawText = next.composerText
            let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty || !next.attachments.isEmpty else { return ReduceResult(state: next) }
            let targetProjectId = next.selectedProjectId?.trimmingCharacters(in: .whitespacesAndNewlines)
            let hasSelectedProject = targetProjectId?.isEmpty == false
            let parsedDirective = hasSelectedProject ? nil : parseHomeProjectDirective(trimmed)
            if (hasSelectedProject || parsedDirective != nil) && !next.attachments.isEmpty {
                next.errorKind = .send
                next.errorMessage = "프로젝트 담당자에게는 첨부 파일을 함께 보낼 수 없어요. 첨부를 빼거나 받는 곳을 ‘프로젝트 없이’로 바꿔 보내 주세요."
                return ReduceResult(state: next)
            }
            if hasSelectedProject, let targetProjectId {
                guard !trimmed.isEmpty else { return ReduceResult(state: next) }
                next.nextSendToken += 1
                let token = next.nextSendToken
                next.activeSendToken = token
                next.activeSendIsChoice = false
                next.activeSendDefaultReset = false
                next.pendingChoiceBlockId = nil
                next.pendingSentAttachments = []
                next.pendingSentMaterialRef = next.attachedMaterial?.ref
                next.materialSendRefusal = nil
                next.pendingStarterPrompt = nil
                next.starterUndo = nil
                let targetLabel = next.selectedProjectName ?? targetProjectId
                next.composerText = ""
                next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
                next.isSending = true
                next.errorMessage = nil
                next.projectRequestState = .sending(targetLabel: targetLabel, content: rawText)
                return ReduceResult(
                    state: next,
                    effects: [
                        .sendHomeProjectRequest(
                            input: HomeProjectRequestInput(
                                content: rawText,
                                targetProjectId: targetProjectId,
                                materialRef: next.attachedMaterial?.ref
                            ),
                            rawInput: rawText,
                            fallbackTargetName: targetLabel,
                            sendToken: token
                        )
                    ]
                )
            }
            if let directive = parsedDirective {
                next.nextSendToken += 1
                let token = next.nextSendToken
                next.activeSendToken = token
                next.activeSendIsChoice = false
                next.activeSendDefaultReset = false
                next.pendingChoiceBlockId = nil
                next.pendingSentAttachments = []
                next.pendingSentMaterialRef = next.attachedMaterial?.ref
                next.materialSendRefusal = nil
                next.pendingStarterPrompt = nil
                next.starterUndo = nil
                next.composerText = ""
                next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
                next.isSending = true
                next.errorMessage = nil
                next.projectRequestState = .sending(targetLabel: directive.projectName, content: directive.content)
                return ReduceResult(
                    state: next,
                    effects: [
                        .sendHomeProjectRequest(
                            input: HomeProjectRequestInput(
                                content: directive.content,
                                projectName: directive.projectName,
                                materialRef: next.attachedMaterial?.ref
                            ),
                            rawInput: rawText,
                            fallbackTargetName: directive.projectName,
                            sendToken: token
                        )
                    ]
                )
            }
            let submittedAttachments = next.attachments
            let attachedRef = next.attachedMaterial?.ref
            next.nextSendToken += 1
            let token = next.nextSendToken
            next.activeSendToken = token
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = next.selectedModel?.isDefaultReset == true
            next.pendingChoiceBlockId = nil
            next.pendingSentAttachments = submittedAttachments
            next.pendingSentRawText = rawText
            next.pendingSentMaterialRef = attachedRef
            next.materialSendRefusal = nil
            next.pendingStarterPrompt = nil
            next.starterUndo = nil
            let structuredAttachments = submittedAttachments.map {
                SessionMessageAttachment(
                    name: $0.name,
                    mimeType: $0.mimeType,
                    sizeBytes: $0.sizeBytes,
                    kind: $0.isImage ? "image" : "file"
                )
            }
            let displayText = trimmed.isEmpty ? "첨부 파일 \(submittedAttachments.count)개" : trimmed
            let baseline = next.persistedMessages.count
                + Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages).count
            let pending = PendingOrchestratorPrompt(
                sendToken: token,
                sessionId: next.sessionId,
                baselineCount: baseline,
                rawText: trimmed,
                attachments: structuredAttachments,
                message: OrchestratorMessage(
                    id: "pending-\(token)",
                    role: .user,
                    text: displayText,
                    rawText: trimmed,
                    attachments: structuredAttachments,
                    timestamp: Date()
                )
            )
            next.pendingMessages.append(pending)
            next.messages = next.persistedMessages
                + Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages).map(\.message)
            next.composerText = ""
            next.attachments = []
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            next.isSending = true
            next.isAwaitingReply = true
            next.errorMessage = nil
            let effectText = attachedRef == nil ? trimmed : rawText
            return ReduceResult(
                state: next,
                effects: [
                    .sendPrompt(
                        text: effectText,
                        attachments: submittedAttachments,
                        model: next.selectedModel,
                        sendToken: token,
                        materialRef: attachedRef
                    )
                ]
            )

        case .promptAccepted(let sessionId, let status, _, let sendToken, let turnId, let itemId, let clientMessageId):
            guard next.activeSendToken == sendToken else { return ReduceResult(state: next) }
            next.activeSendToken = nil
            if !next.activeSendIsChoice && next.composerText.isEmpty { next.pickedHomeBot = nil }
            let submittedIds = Set(next.pendingSentAttachments.map(\.id))
            next.pendingSentAttachments = []
            next.pendingSentRawText = nil
            if let sentMaterial = next.pendingSentMaterialRef {
                next.pendingSentMaterialRef = nil
                if next.attachedMaterial?.ref == sentMaterial {
                    next.attachedMaterial = nil
                    next.materialSendRefusal = nil
                }
            }
            if !submittedIds.isEmpty {
                next.attachments.removeAll { submittedIds.contains($0.id) }
            }
            next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            if next.activeSendIsChoice {
                next.confirmedChoiceCount += 1
                if let blockId = next.pendingChoiceBlockId {
                    next.submittedChoiceBlockIds.insert(blockId)
                }
            }
            next.pendingChoiceBlockId = nil
            next.activeSendIsChoice = false
            let sentDefaultReset = next.activeSendDefaultReset
            next.activeSendDefaultReset = false
            next.isSending = false
            next.errorMessage = nil
            if sentDefaultReset {
                if next.selectedModel?.isDefaultReset == true {
                    next.selectedModel = nil
                }
                next.currentModel = ComposerModel.defaultModelId
            }
            if let sessionId, !sessionId.isEmpty {
                if next.sessionId != nil && next.sessionId != sessionId {
                    next.currentHostLoginInUse = false
                }
                next.sessionId = sessionId
            }
            if let status, !status.isEmpty {
                next.sessionStatus = status
            }
            if let idx = next.pendingMessages.firstIndex(where: { $0.sendToken == sendToken }) {
                next.pendingMessages[idx] = next.pendingMessages[idx].withServerReceipt(
                    sessionId: sessionId ?? next.sessionId,
                    itemId: itemId,
                    turnId: turnId,
                    clientMessageId: clientMessageId
                )
            }
            next.messages = next.persistedMessages
                + Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages).map(\.message)
            next.loadGeneration += 1
            next.isFetching = true
            next.isAwaitingReply = true
            return ReduceResult(
                state: next,
                effects: [.fetchSession(knownSessionId: next.sessionId, resolveSession: next.sessionId == nil, generation: next.loadGeneration)]
            )

        case .sendFailed(let message, let sentText, let sendToken, let refusal):
            guard next.activeSendToken == sendToken else { return ReduceResult(state: next) }
            next.activeSendToken = nil
            let wasChoice = next.activeSendIsChoice
            let restoredAttachments = next.pendingSentAttachments
            let restoredText = next.pendingSentRawText ?? sentText
            next.pendingSentAttachments = []
            next.pendingSentRawText = nil
            next.pendingSentMaterialRef = nil
            next.pendingChoiceBlockId = nil
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = false
            next.isSending = false
            if let removedIdx = next.pendingMessages.firstIndex(where: { $0.sendToken == sendToken }) {
                let removed = next.pendingMessages.remove(at: removedIdx)
                next.pendingMessages = next.pendingMessages.map { item in
                    let sameSession = item.sessionId == removed.sessionId
                    if sameSession && item.baselineCount > removed.baselineCount {
                        return item.withBaselineCount(item.baselineCount - 1)
                    }
                    return item
                }
            }
            let visiblePending = Self.pendingMessagesForSession(next.sessionId, in: next.pendingMessages)
            next.messages = next.persistedMessages + visiblePending.map(\.message)
            if visiblePending.isEmpty && !next.isActiveTurn {
                next.isAwaitingReply = false
            }
            if !wasChoice {
                if !restoredText.isEmpty && next.composerText.isEmpty {
                    next.composerText = restoredText
                }
                if !restoredAttachments.isEmpty {
                    let existingIds = Set(next.attachments.map(\.id))
                    let missing = restoredAttachments.filter { !existingIds.contains($0.id) }
                    if !missing.isEmpty {
                        next.attachments = missing + next.attachments
                    }
                }
                next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            }
            next.materialSendRefusal = refusal
            next.errorKind = .send
            next.errorMessage = message
            return ReduceResult(state: next)

        case .projectRequestResolved(let result, let content, let fallbackTargetName, let sendToken):
            guard next.activeSendToken == sendToken else { return ReduceResult(state: next) }
            next.activeSendToken = nil
            next.activeSendDefaultReset = false
            next.isSending = false
            switch result {
            case .delivered(let bindingId, _, let projectId, let sessionId):
                if let sentMaterial = next.pendingSentMaterialRef {
                    next.pendingSentMaterialRef = nil
                    if next.attachedMaterial?.ref == sentMaterial {
                        next.attachedMaterial = nil
                        next.materialSendRefusal = nil
                        next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
                    }
                }
                next.projectRequestState = .delivered(
                    bindingId: bindingId,
                    projectId: projectId,
                    projectName: fallbackTargetName,
                    sessionId: sessionId,
                    content: content
                )
            case .ambiguous(let bindingId, _, let reason, let candidates, _):
                next.pendingSentMaterialRef = nil
                next.projectRequestState = .ambiguous(
                    bindingId: bindingId,
                    reason: reason,
                    content: content,
                    candidates: candidates,
                    confirmingProjectId: nil,
                    error: nil
                )
            }
            return ReduceResult(state: next)

        case .projectRequestFailed(let targetLabel, let rawInput, let content, let message, let sendToken, let refusal):
            guard next.activeSendToken == sendToken else { return ReduceResult(state: next) }
            next.activeSendToken = nil
            next.activeSendDefaultReset = false
            next.pendingSentMaterialRef = nil
            next.isSending = false
            if next.composerText.isEmpty {
                next.composerText = rawInput
                next.draftsByTarget.setDraft(next.currentDraftSnapshot, for: next.activeDraftTarget)
            }
            next.materialSendRefusal = refusal
            next.projectRequestState = .error(targetLabel: targetLabel, content: content, message: message)
            return ReduceResult(state: next)

        case .confirmProjectCandidate(let candidate):
            guard case .ambiguous(
                let bindingId,
                let reason,
                let content,
                let candidates,
                let confirmingProjectId,
                _
            ) = next.projectRequestState,
            confirmingProjectId == nil, candidates.contains(candidate) else {
                return ReduceResult(state: next)
            }
            next.projectRequestState = .ambiguous(
                bindingId: bindingId,
                reason: reason,
                content: content,
                candidates: candidates,
                confirmingProjectId: candidate.projectId,
                error: nil
            )
            return ReduceResult(
                state: next,
                effects: [
                    .confirmHomeProjectRequest(
                        bindingId: bindingId,
                        input: ConfirmHomeProjectRequestInput(
                            content: content,
                            targetProjectId: candidate.projectId,
                            targetEpoch: candidate.targetEpoch
                        ),
                        chosenProjectName: candidate.projectName
                    )
                ]
            )

        case .projectCandidateConfirmed(let result, let chosenProjectName, let expectedBindingId):
            guard case .ambiguous(let bindingId, _, let content, _, _, _) = next.projectRequestState,
                  bindingId == expectedBindingId else {
                return ReduceResult(state: next)
            }
            switch result {
            case .delivered(let resolvedBindingId, _, let projectId, let sessionId):
                next.projectRequestState = .delivered(
                    bindingId: resolvedBindingId,
                    projectId: projectId,
                    projectName: chosenProjectName,
                    sessionId: sessionId,
                    content: content
                )
            case .ambiguous(let nextBindingId, _, let nextReason, let nextCandidates, _):
                next.projectRequestState = .ambiguous(
                    bindingId: nextBindingId,
                    reason: nextReason,
                    content: content,
                    candidates: nextCandidates,
                    confirmingProjectId: nil,
                    error: nil
                )
            }
            return ReduceResult(state: next)

        case .projectCandidateConfirmFailed(let expectedBindingId, let message):
            guard case .ambiguous(let bindingId, let reason, let content, let candidates, _, _) = next.projectRequestState,
                  bindingId == expectedBindingId else {
                return ReduceResult(state: next)
            }
            next.projectRequestState = .ambiguous(
                bindingId: bindingId,
                reason: reason,
                content: content,
                candidates: candidates,
                confirmingProjectId: nil,
                error: message
            )
            return ReduceResult(state: next)

        case .dismissProjectRequestCard:
            next.projectRequestState = .idle
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            return ReduceResult(state: OrchestratorState())
        }
    }

    private static func pendingMessagesForSession(
        _ sessionId: String?,
        in pending: [PendingOrchestratorPrompt]
    ) -> [PendingOrchestratorPrompt] {
        let normalizedTarget = sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
        return pending.filter { item in
            guard let itemSession = item.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !itemSession.isEmpty else {
                return true
            }
            guard let normalizedTarget, !normalizedTarget.isEmpty else {
                return true
            }
            return itemSession == normalizedTarget
        }
    }

    private static func unresolvedPending(
        _ pending: [PendingOrchestratorPrompt],
        persisted: [OrchestratorMessage],
        loadedSessionId: String
    ) -> [PendingOrchestratorPrompt] {
        var matchedIndices = Set<Int>()
        let hasAnyPersistedTurnId = persisted.contains { $0.role == .user && $0.turnId != nil }
        let hasAnyPersistedClientId = persisted.contains { $0.role == .user && $0.clientMessageId != nil }

        return pending.filter { item in
            if let itemSession = item.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
               !itemSession.isEmpty,
               itemSession != loadedSessionId {
                return true
            }

            if let serverItemId = item.serverItemId, !serverItemId.isEmpty {
                for idx in persisted.indices where !matchedIndices.contains(idx) {
                    let candidate = persisted[idx]
                    if candidate.role == .user && candidate.id == serverItemId {
                        matchedIndices.insert(idx)
                        return false
                    }
                }
                return true
            }

            if let clientMessageId = item.clientMessageId, !clientMessageId.isEmpty, hasAnyPersistedClientId {
                for idx in persisted.indices where !matchedIndices.contains(idx) {
                    let candidate = persisted[idx]
                    if candidate.role == .user && candidate.clientMessageId == clientMessageId {
                        matchedIndices.insert(idx)
                        return false
                    }
                }
                return true
            }

            if let serverTurnId = item.serverTurnId, !serverTurnId.isEmpty, hasAnyPersistedTurnId {
                for idx in persisted.indices where !matchedIndices.contains(idx) {
                    let candidate = persisted[idx]
                    if candidate.role == .user && candidate.turnId == serverTurnId {
                        matchedIndices.insert(idx)
                        return false
                    }
                }
                return true
            }

            let targetRawText = item.rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            let startIndex = min(item.baselineCount, persisted.count)
            for idx in startIndex..<persisted.count where !matchedIndices.contains(idx) {
                let candidate = persisted[idx]
                guard candidate.role == .user else { continue }
                let candidateRawText = candidate.rawText.trimmingCharacters(in: .whitespacesAndNewlines)
                if candidateRawText == targetRawText
                    && SessionMessageAttachment.matchesList(item.attachments, candidate.attachments) {
                    matchedIndices.insert(idx)
                    return false
                }
            }
            return true
        }
    }
}

public struct ProjectsState: Sendable, Equatable {
    public var projects: [ProjectSummary]
    public var projectlessSessions: [ProjectSessionSummary]
    public var serverCapabilities: PhaseBServerCapabilities
    public var selectedProjectId: String?
    public var issues: [IssueSummary]
    public var materialsByProjectId: [String: [ProjectMaterialItem]]
    public var materialsLoadingProjectIds: Set<String>
    public var materialsErrorByProjectId: [String: String]
    public var materialPreview: ProjectMaterialPreview?
    public var materialPreviewLoadingId: String?
    public var materialPreviewError: String?
    public var isLoading: Bool
    public var errorMessage: String?
    public var loadedRevision: UInt64

    public init(
        projects: [ProjectSummary] = [],
        projectlessSessions: [ProjectSessionSummary] = [],
        serverCapabilities: PhaseBServerCapabilities = .unavailable,
        selectedProjectId: String? = nil,
        issues: [IssueSummary] = [],
        materialsByProjectId: [String: [ProjectMaterialItem]] = [:],
        materialsLoadingProjectIds: Set<String> = [],
        materialsErrorByProjectId: [String: String] = [:],
        materialPreview: ProjectMaterialPreview? = nil,
        materialPreviewLoadingId: String? = nil,
        materialPreviewError: String? = nil,
        isLoading: Bool = false,
        errorMessage: String? = nil,
        loadedRevision: UInt64 = 0
    ) {
        self.projects = projects
        self.projectlessSessions = projectlessSessions
        self.serverCapabilities = serverCapabilities
        self.selectedProjectId = selectedProjectId
        self.issues = issues
        self.materialsByProjectId = materialsByProjectId
        self.materialsLoadingProjectIds = materialsLoadingProjectIds
        self.materialsErrorByProjectId = materialsErrorByProjectId
        self.materialPreview = materialPreview
        self.materialPreviewLoadingId = materialPreviewLoadingId
        self.materialPreviewError = materialPreviewError
        self.isLoading = isLoading
        self.errorMessage = errorMessage
        self.loadedRevision = loadedRevision
    }
}

public enum ProjectsIntent: Sendable, Equatable {
    case load
    case loaded([ProjectSummary])
    case loadedWithCapabilities([ProjectSummary], PhaseBServerCapabilities)
    case loadedSnapshot([ProjectSummary], PhaseBServerCapabilities, [ProjectSessionSummary])
    case sessionPinUpdated(sessionId: String, pinnedAt: String?)
    case selectProject(String)
    case issuesLoaded([IssueSummary])
    case loadMaterials(projectId: String, query: String? = nil)
    case materialsLoaded(projectId: String, result: ProjectMaterialListResult)
    case materialsFailed(projectId: String, message: String)
    case previewMaterial(projectId: String, materialId: String, forSend: Bool = false)
    case materialPreviewLoaded(ProjectMaterialPreview)
    case materialPreviewFailed(String)
    case dismissMaterialPreview
    case loadFailed(String)
    case resetForConnectionChange
}

public enum ProjectsEffect: Sendable, Equatable {
    case fetchProjects
    case fetchIssues(projectId: String)
    case fetchMaterials(projectId: String, query: String?)
    case fetchMaterialPreview(projectId: String, materialId: String, forSend: Bool)
}

public struct ProjectsReducer: MviReducer {
    public init() {}

    public func reduce(
        state: ProjectsState,
        intent: ProjectsIntent
    ) -> ReduceResult<ProjectsState, ProjectsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchProjects])

        case .loaded(let projects):
            return Self.applyLoaded(projects: projects, capabilities: nil, projectlessSessions: nil, into: next)

        case .loadedWithCapabilities(let projects, let capabilities):
            next.loadedRevision &+= 1
            return Self.applyLoaded(projects: projects, capabilities: capabilities, projectlessSessions: nil, into: next)

        case .loadedSnapshot(let projects, let capabilities, let projectlessSessions):
            next.loadedRevision &+= 1
            return Self.applyLoaded(projects: projects, capabilities: capabilities, projectlessSessions: projectlessSessions, into: next)

        case .sessionPinUpdated(let sessionId, let pinnedAt):
            next.projects = next.projects.map { project in
                guard project.sessions.contains(where: { $0.id == sessionId }) else { return project }
                let updated = project.sessions.map { session in
                    session.id == sessionId ? session.withPinnedAt(pinnedAt) : session
                }
                return project.withSessions(updated)
            }
            if next.projectlessSessions.contains(where: { $0.id == sessionId }) {
                next.projectlessSessions = next.projectlessSessions.map { session in
                    session.id == sessionId ? session.withPinnedAt(pinnedAt) : session
                }
            }
            return ReduceResult(state: next)

        case .selectProject(let id):
            guard let project = next.projects.first(where: { $0.id == id }) else { return ReduceResult(state: next) }
            if next.selectedProjectId != id { next.issues = [] }
            next.selectedProjectId = id
            if project.isGeneralProject {
                next.issues = []
                return ReduceResult(state: next)
            }
            return ReduceResult(state: next, effects: [.fetchIssues(projectId: id)])

        case .issuesLoaded(let issues):
            guard issues.allSatisfy({ $0.projectId == next.selectedProjectId }) else { return ReduceResult(state: next) }
            next.issues = issues
            return ReduceResult(state: next)

        case .loadMaterials(let projectId, let query):
            guard next.serverCapabilities.supportsProjectsMaterials else {
                return ReduceResult(state: next)
            }
            next.materialsLoadingProjectIds.insert(projectId)
            next.materialsErrorByProjectId.removeValue(forKey: projectId)
            return ReduceResult(state: next, effects: [.fetchMaterials(projectId: projectId, query: query)])

        case .materialsLoaded(let projectId, let result):
            next.materialsLoadingProjectIds.remove(projectId)
            next.materialsErrorByProjectId.removeValue(forKey: projectId)
            next.materialsByProjectId[projectId] = result.items
            return ReduceResult(state: next)

        case .materialsFailed(let projectId, let message):
            next.materialsLoadingProjectIds.remove(projectId)
            next.materialsErrorByProjectId[projectId] = message
            return ReduceResult(state: next)

        case .previewMaterial(let projectId, let materialId, let forSend):
            guard next.serverCapabilities.supportsProjectsMaterials else {
                return ReduceResult(state: next)
            }
            next.materialPreviewLoadingId = materialId
            next.materialPreviewError = nil
            return ReduceResult(
                state: next,
                effects: [.fetchMaterialPreview(projectId: projectId, materialId: materialId, forSend: forSend)]
            )

        case .materialPreviewLoaded(let preview):
            next.materialPreviewLoadingId = nil
            next.materialPreviewError = nil
            next.materialPreview = preview
            return ReduceResult(state: next)

        case .materialPreviewFailed(let message):
            next.materialPreviewLoadingId = nil
            next.materialPreviewError = message
            return ReduceResult(state: next)

        case .dismissMaterialPreview:
            next.materialPreview = nil
            next.materialPreviewLoadingId = nil
            next.materialPreviewError = nil
            return ReduceResult(state: next)

        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            return ReduceResult(state: ProjectsState())
        }
    }

    private static func applyLoaded(
        projects: [ProjectSummary],
        capabilities: PhaseBServerCapabilities?,
        projectlessSessions: [ProjectSessionSummary]?,
        into state: ProjectsState
    ) -> ReduceResult<ProjectsState, ProjectsEffect> {
        var next = state
        next.isLoading = false
        next.projects = projects
        if let projectlessSessions {
            next.projectlessSessions = projectlessSessions
        }
        if let capabilities {
            next.serverCapabilities = capabilities
            if !capabilities.supportsProjectsMaterials {
                next.materialsByProjectId = [:]
                next.materialsLoadingProjectIds = []
                next.materialsErrorByProjectId = [:]
                next.materialPreview = nil
                next.materialPreviewLoadingId = nil
                next.materialPreviewError = nil
            }
        }
        if let id = next.selectedProjectId, !projects.contains(where: { $0.id == id }) {
            next.selectedProjectId = nil
            next.issues = []
        }
        if let selectedId = next.selectedProjectId,
           let selected = projects.first(where: { $0.id == selectedId }),
           selected.isGeneralProject {
            next.issues = []
        }
        if next.selectedProjectId == nil, let first = projects.first {
            next.selectedProjectId = first.id
            if first.isGeneralProject {
                next.issues = []
                return ReduceResult(state: next)
            }
            return ReduceResult(state: next, effects: [.fetchIssues(projectId: first.id)])
        }
        return ReduceResult(state: next)
    }
}

public struct SessionSendFingerprint: Sendable, Equatable {
    public let text: String
    public let attachmentIds: [String]
    public let materialRef: MaterialRef?
    public let quoteRefs: [QuoteRef]

    public init(
        text: String,
        attachmentIds: [String],
        materialRef: MaterialRef?,
        quoteRefs: [QuoteRef]
    ) {
        self.text = text
        self.attachmentIds = attachmentIds
        self.materialRef = materialRef
        self.quoteRefs = quoteRefs
    }
}

public struct PendingSessionClientMessageId: Sendable, Equatable {
    public let fingerprint: SessionSendFingerprint
    public let clientMessageId: String

    public init(fingerprint: SessionSendFingerprint, clientMessageId: String) {
        self.fingerprint = fingerprint
        self.clientMessageId = clientMessageId
    }
}

public struct SessionChoiceClientMessageKey: Sendable, Equatable, Hashable {
    public let sessionId: String
    public let anchorMessageId: String?
    public let text: String

    public init(sessionId: String, anchorMessageId: String?, text: String) {
        self.sessionId = sessionId
        self.anchorMessageId = anchorMessageId
        self.text = text
    }
}

public enum SessionClientMessageIdPolicy {
    public static let maxLength = 256

    public static func resolve(_ explicit: String?) -> String {
        if let trimmed = explicit?.trimmingCharacters(in: .whitespacesAndNewlines),
           !trimmed.isEmpty,
           trimmed.utf8.count <= maxLength {
            return trimmed
        }
        return UUID().uuidString
    }

    public static func shouldPreserve(after error: Error) -> Bool {
        if let apiError = error as? ConversationRecallApiError {
            if apiError.statusCode == 401 {
                return false
            }
            let code = apiError.code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return code != "idempotency_key_conflict" && code != "invalid_client_message_id"
        }
        if let domainError = error as? DomainError {
            switch domainError {
            case .unauthorized:
                return false
            case .serverRefused(let code, _):
                let clean = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                return clean != "idempotency_key_conflict" && clean != "invalid_client_message_id"
            default:
                return true
            }
        }
        return true
    }
}

public enum SessionCompactionPhase: Sendable, Equatable {
    case idle
    case busy(sendToken: Int)
    case done
    case failed(message: String?)
    case interrupted(message: String?)
}

public struct SessionCompactionStatus: Sendable, Equatable {
    public var phase: SessionCompactionPhase
    public var focus: String?
    public var anchorMessageId: String?
    public var anchorCaptured: Bool

    public init(
        phase: SessionCompactionPhase,
        focus: String? = nil,
        anchorMessageId: String? = nil,
        anchorCaptured: Bool = false
    ) {
        self.phase = phase
        self.focus = focus
        self.anchorMessageId = anchorMessageId
        self.anchorCaptured = anchorCaptured || anchorMessageId != nil
    }

    public func isDoneSuperseded(by messages: [ProjectSessionMessage]) -> Bool {
        guard case .done = phase else { return false }
        guard anchorCaptured else { return true }
        let latestSentId = messages.last { $0.turnState.isSent }?.id
        return anchorMessageId.map { anchorId in
            latestSentId != nil && latestSentId != anchorId
        } ?? (latestSentId != nil)
    }
}

public struct SessionChoiceSendFailure: Sendable, Equatable {
    public let sendToken: Int
    public let message: String
    public let isUncertainOutcome: Bool

    public init(sendToken: Int, message: String, isUncertainOutcome: Bool) {
        self.sendToken = sendToken
        self.message = message
        self.isUncertainOutcome = isUncertainOutcome
    }
}

public struct FailoverRetryPayload: Sendable, Equatable {
    public let text: String
    public let model: ComposerModel?
    public let attachments: [ChatAttachmentDraft]
    public let materialRef: MaterialRef?
    public let quoteRefs: [QuoteRef]
    public let clientMessageId: String?

    public init(
        text: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        materialRef: MaterialRef? = nil,
        quoteRefs: [QuoteRef] = [],
        clientMessageId: String? = nil
    ) {
        self.text = text
        self.model = model
        self.attachments = attachments
        self.materialRef = materialRef
        self.quoteRefs = quoteRefs
        self.clientMessageId = clientMessageId
    }

    public var hasContent: Bool {
        !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !attachments.isEmpty
    }
}

public struct ProjectSessionState: Sendable, Equatable {
    public static let maxAwaitingReplyIdlePolls = 4

    public var sessionId: String
    public var projectName: String
    public var session: ProjectSessionSummary?
    public var messages: [ProjectSessionMessage]
    public var reportedTodoLists: [SessionReportedTodoList]
    public var activeTodoPlan: ActiveTodoPlan? = nil
    public var supplements: SessionDetailSupplements? = nil
    public var observedSubagents: [SessionObservedSubagent]
    public var activityCards: [SessionActivityCard] = []
    public var completionChecks: [CompletionCheck]
    public var automaticReturns: [AutomaticReturn]
    public var subagentStopPhases: [String: SubagentStopPhase]
    public var expiredSubagentControlIds: Set<String>
    public var userQuestions: [SessionUserQuestion]
    public var questionDrafts: [String: SessionQuestionDraft]
    public var questionPhases: [String: SessionQuestionPhase]
    public var questionDraftsBySessionId: [String: [String: SessionQuestionDraft]] = [:]
    public var questionPhasesBySessionId: [String: [String: SessionQuestionPhase]] = [:]
    public var choiceOutcomesBySessionId: [String: [String: SessionChoiceOutcome]] = [:]
    public var submittedChoiceMessageIdsBySessionId: [String: Set<String>] = [:]
    public var pendingChoiceBySendToken: [Int: SessionPendingChoiceContext] = [:]
    public var compactedSessionId: String? = nil
    public var compactionStatusBySessionId: [String: SessionCompactionStatus] = [:]
    public var followups: SessionFollowups? = nil
    public var dismissedFollowupItemId: String? = nil
    public var followupIndex: Int = 0
    public var isRealtimeConnected: Bool
    public var isOffline: Bool = false
    public var isDeleted: Bool = false
    public var accessState: SessionAccessState = .accessible
    public var queuedMessages: [QueuedSessionMessage] = []
    public var queueActionMessageId: String? = nil
    public var heldQueuedMessageIds: Set<String> = []
    public var queueNotice: String? = nil
    public var pendingQueueSendNowWasActive: Bool? = nil
    public var selectedModel: ComposerModel?
    public var activeSendModel: ComposerModel? = nil
    public var composerText: String
    public var attachments: [ChatAttachmentDraft]
    public var attachedMaterial: AttachedMaterialDraft?
    public var materialSendRefusal: MaterialSendRefusalKind?
    public var attachedQuotes: [AttachedQuoteDraft]
    public var recallSendRefusal: ConversationRecallBlockReason?
    public var draftsBySessionId: [String: ComposerDraftSnapshot]
    public var pendingSubmissionsBySessionId: [String: [PendingComposerSubmission]]
    public var pendingClientMessageIdsBySessionId: [String: PendingSessionClientMessageId]
    public var choiceClientMessageIds: [SessionChoiceClientMessageKey: String]
    public var clientMessageIdsBySendToken: [Int: String]
    public var isLoading: Bool
    public var isFetching: Bool
    public var hasPendingResync: Bool
    public var loadGeneration: Int
    public var isSending: Bool
    public var isContextHandoffInFlight: Bool = false
    public var isInterrupting: Bool
    public var isAwaitingReply: Bool
    public var awaitingReplyBaselineCount: Int?
    public var awaitingReplyBaselineMessageId: String?
    public var awaitingReplyIdlePolls: Int
    public var sendingAttachmentCount: Int
    public var liveProgressLabel: String?
    public var turnStartedAt: Date?
    public var activeTurnId: String?
    public var livenessGuard: ProgressLivenessGuard
    public var activeSendToken: Int?
    public var nextSendToken: Int
    public var activeSendIsChoice: Bool
    public var activeSendDefaultReset: Bool
    public var activeSendPreservesDraft = false
    public var sessionsSendingElsewhere: Set<String> = []
    public var confirmedChoiceCount: Int
    public var lastChoiceSendFailure: SessionChoiceSendFailure? = nil
    public var errorMessage: String?
    public var loads = 0
    public var movedSession: MovedSession?
    public var deliveryBySessionId: [String: SessionDelivery] = [:]
    public var retiredSendToken = 0
    public var failoverNotice: SessionFailoverNotice?
    public var failoverRetryPayload: FailoverRetryPayload?
    public var activeRetryFailoverNotice: SessionFailoverNotice? = nil
    public var activeRetryFailoverPayload: FailoverRetryPayload? = nil
    public var lastSubmittedPayloadBySessionId: [String: FailoverRetryPayload] = [:]
    public var realtimeOverviewRevision: UInt64 = 0
    public var earlierTurnsState: EarlierTurnsLoadState = .idle(hasMore: false, earlierCount: 0)
    public var oldestTurnId: String? = nil
    public var inFlightEarlierTurnsCursor: String? = nil

    public init(
        sessionId: String = "",
        projectName: String = "",
        session: ProjectSessionSummary? = nil,
        messages: [ProjectSessionMessage] = [],
        reportedTodoLists: [SessionReportedTodoList] = [],
        activeTodoPlan: ActiveTodoPlan? = nil,
        observedSubagents: [SessionObservedSubagent] = [],
        activityCards: [SessionActivityCard] = [],
        completionChecks: [CompletionCheck] = [],
        automaticReturns: [AutomaticReturn] = [],
        subagentStopPhases: [String: SubagentStopPhase] = [:],
        expiredSubagentControlIds: Set<String> = [],
        userQuestions: [SessionUserQuestion] = [],
        questionDrafts: [String: SessionQuestionDraft] = [:],
        questionPhases: [String: SessionQuestionPhase] = [:],
        isRealtimeConnected: Bool = true,
        composerText: String = "",
        attachments: [ChatAttachmentDraft] = [],
        attachedMaterial: AttachedMaterialDraft? = nil,
        materialSendRefusal: MaterialSendRefusalKind? = nil,
        attachedQuotes: [AttachedQuoteDraft] = [],
        recallSendRefusal: ConversationRecallBlockReason? = nil,
        draftsBySessionId: [String: ComposerDraftSnapshot] = [:],
        pendingSubmissionsBySessionId: [String: [PendingComposerSubmission]] = [:],
        pendingClientMessageIdsBySessionId: [String: PendingSessionClientMessageId] = [:],
        choiceClientMessageIds: [SessionChoiceClientMessageKey: String] = [:],
        clientMessageIdsBySendToken: [Int: String] = [:],
        isLoading: Bool = false,
        isFetching: Bool = false,
        hasPendingResync: Bool = false,
        loadGeneration: Int = 0,
        isSending: Bool = false,
        isInterrupting: Bool = false,
        isAwaitingReply: Bool = false,
        awaitingReplyBaselineCount: Int? = nil,
        awaitingReplyIdlePolls: Int = 0,
        sendingAttachmentCount: Int = 0,
        liveProgressLabel: String? = nil,
        turnStartedAt: Date? = nil,
        activeTurnId: String? = nil,
        livenessGuard: ProgressLivenessGuard = ProgressLivenessGuard(),
        activeSendToken: Int? = nil,
        nextSendToken: Int = 0,
        activeSendIsChoice: Bool = false,
        activeSendDefaultReset: Bool = false,
        confirmedChoiceCount: Int = 0,
        errorMessage: String? = nil
    ) {
        self.sessionId = sessionId
        self.projectName = projectName
        self.session = session
        self.messages = messages
        self.reportedTodoLists = reportedTodoLists
        self.activeTodoPlan = activeTodoPlan
        self.observedSubagents = observedSubagents
        self.activityCards = activityCards
        self.completionChecks = completionChecks
        self.automaticReturns = automaticReturns
        self.subagentStopPhases = subagentStopPhases
        self.expiredSubagentControlIds = expiredSubagentControlIds
        self.userQuestions = userQuestions
        self.questionDrafts = questionDrafts
        self.questionPhases = questionPhases
        self.isRealtimeConnected = isRealtimeConnected
        self.composerText = composerText
        self.attachments = attachments
        self.attachedMaterial = attachedMaterial
        self.materialSendRefusal = materialSendRefusal
        self.attachedQuotes = attachedQuotes
        self.recallSendRefusal = recallSendRefusal
        self.draftsBySessionId = draftsBySessionId
        self.pendingSubmissionsBySessionId = pendingSubmissionsBySessionId
        self.pendingClientMessageIdsBySessionId = pendingClientMessageIdsBySessionId
        self.choiceClientMessageIds = choiceClientMessageIds
        self.clientMessageIdsBySendToken = clientMessageIdsBySendToken
        self.isLoading = isLoading
        self.isFetching = isFetching
        self.hasPendingResync = hasPendingResync
        self.loadGeneration = loadGeneration
        self.isSending = isSending
        self.isInterrupting = isInterrupting
        self.isAwaitingReply = isAwaitingReply
        self.awaitingReplyBaselineCount = awaitingReplyBaselineCount
        self.awaitingReplyIdlePolls = awaitingReplyIdlePolls
        self.sendingAttachmentCount = sendingAttachmentCount
        self.liveProgressLabel = liveProgressLabel
        self.turnStartedAt = turnStartedAt
        self.activeTurnId = activeTurnId
        self.livenessGuard = livenessGuard
        self.activeSendToken = activeSendToken
        self.nextSendToken = nextSendToken
        self.activeSendIsChoice = activeSendIsChoice
        self.activeSendDefaultReset = activeSendDefaultReset
        self.confirmedChoiceCount = confirmedChoiceCount
        self.errorMessage = errorMessage
    }

    public struct VisibleFollowup: Sendable, Equatable {
        public let itemId: String
        public let suggestion: FollowupSuggestion
        public let index: Int
        public let total: Int
    }

    public func visibleFollowupSuggestion(
        settings: FollowupsSettings,
        canCompose: Bool,
        hasPendingApproval: Bool = false,
        hasPendingDecisionCard: Bool = false
    ) -> VisibleFollowup? {
        guard settings.enabled,
              canCompose,
              !isOffline,
              isRealtimeConnected,
              !accessState.isUnavailable,
              !isTurnInFlight,
              !isSendBusy,
              !isInterrupting,
              session?.isArchived != true,
              composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              attachments.isEmpty,
              attachedMaterial == nil,
              attachedQuotes.isEmpty,
              !userQuestions.contains(where: acceptsQuestionInput),
              !hasPendingDecisionCard,
              !hasPendingApproval,
              let followups,
              !followups.suggestions.isEmpty,
              dismissedFollowupItemId != followups.itemId else {
            return nil
        }
        let total = followups.suggestions.count
        let safeIndex = ((followupIndex % total) + total) % total
        return VisibleFollowup(
            itemId: followups.itemId,
            suggestion: followups.suggestions[safeIndex],
            index: safeIndex,
            total: total
        )
    }

    public var sessionsSendingHere: Set<String> {
        var sending = Set(pendingSubmissionsBySessionId.keys)
        if isSending { sending.insert(sessionId) }
        for (id, status) in compactionStatusBySessionId {
            if case .busy = status.phase { sending.insert(id) }
        }
        return sending
    }

    public var isSendBusy: Bool {
        if case .busy = compactionStatusBySessionId[sessionId]?.phase { return true }
        return isSending || isContextHandoffInFlight || sessionsSendingElsewhere.contains(sessionId)
    }

    public var isTurnInFlight: Bool {
        (session?.isActiveTurn ?? false)
            || isAwaitingReply
            || (liveProgressLabel?.isEmpty == false)
    }

    public var lastSentMessageIndex: Int? {
        messages.lastIndex { $0.turnState.isSent }
    }

    public var lastSentMessage: ProjectSessionMessage? {
        messages.last { $0.turnState.isSent }
    }

    public var sentMessageCount: Int {
        messages.reduce(into: 0) { count, message in
            if message.turnState.isSent {
                count += 1
            }
        }
    }

    public static func latestChoiceMessageId(in messages: [ProjectSessionMessage]) -> String? {
        guard let offset = messages.lastIndex(where: { $0.role == .assistant && $0.turnState.isSent }) else {
            return nil
        }
        guard !messages[(offset + 1)...].contains(where: { $0.role == .user && $0.turnState.isSent }) else {
            return nil
        }
        return messages[offset].id
    }

    public func canStopSubagent(
        _ child: SessionObservedSubagent,
        sessionScope: MobileScope?,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        connectionAllowsControl: Bool = true,
        parentTurnActive: Bool? = nil
    ) -> Bool {
        let resolvedParentTurnActive = parentTurnActive ?? (isTurnInFlight || isSending)
        guard !sessionId.isEmpty,
              connectionAllowsControl,
              sessionScope == .standard,
              !estopActive,
              hostMode != .quarantine,
              hostMode != .adopting,
              isRealtimeConnected,
              session?.isArchived != true,
              !child.isEffectivelyUnconfirmed(parentTurnActive: resolvedParentTurnActive),
              let controlId = child.effectiveControlId,
              !expiredSubagentControlIds.contains(controlId),
              controlId != sessionId.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return false
        }
        switch subagentStopPhases[child.id] {
        case .stopping, .requested, .unknown:
            return false
        case .notice, .none:
            return true
        }
    }
}

public enum ProjectSessionIntent: Sendable, Equatable {
    case open(sessionId: String, projectName: String, cachedSession: ProjectSessionSummary?)
    case refresh
    case forceRefresh
    case realtimeResync
    case realtimeChanged
    case realtimeSchedulesUpdated(sessionId: String)
    case realtimeFailover(sessionId: String, event: ProviderFailoverNotification)
    case clearFailoverNotice
    case retryFailoverMessage
    case loaded(ProjectSessionDetail, generation: Int)
    case loadFailed(String, generation: Int)
    case loadUnavailable(statusCode: Int?, code: String?, message: String, generation: Int)
    case sendQueuedMessageNow(messageId: String)
    case holdQueuedMessage(messageId: String)
    case cancelQueuedMessage(messageId: String)
    case queuedMessageSentNow(sessionId: String, messageId: String, remaining: [QueuedSessionMessage]?)
    case queuedMessageCancelled(sessionId: String, messageId: String, restoredText: String, attachmentCount: Int = 0, remaining: [QueuedSessionMessage]?)
    case queuedMessageActionFailed(sessionId: String, messageId: String, code: String?, message: String)
    case selectModel(ComposerModel?)
    case setContextHandoffInFlight(Bool)
    case contextHandoffSucceeded(
        session: ProjectSessionSummary,
        contextHandoff: SessionContextHandoff,
        noticeItem: ProjectSessionMessage?
    )
    case updateComposer(String)
    case updateAttachments([ChatAttachmentDraft])
    case attachMaterial(AttachedMaterialDraft)
    case clearAttachedMaterial
    case adoptDraft(sessionId: String, draft: ComposerDraftSnapshot)
    case reconcileSentDraft(sessionId: String, submission: PendingComposerSubmission)
    case adoptSendingElsewhere(Set<String>)
    case dismissMaterialRefusal
    case attachQuote(AttachedQuoteDraft)
    case removeQuote(sessionId: String, itemId: String)
    case clearAttachedQuotes
    case dismissRecallRefusal
    case reportRecallSendBlocked(ConversationRecallBlockReason)
    case reportAttachmentError(String)
    case sendMessage
    case sendMessageWithVerifiedQuotes([QuoteRef])
    case submitChoice(String)
    case submitChoiceForCard(String, messageId: String, blockId: String)
    case beginChoiceOutcomeCheck(sessionId: String, messageId: String, blockId: String)
    case choiceOutcomeChecked(sessionId: String, messageId: String, blockId: String, result: SessionChoiceCheckVerdict)
    case resetCheckingQuestionOutcomes(sessionId: String)
    case messageSent(sessionId: String, sentText: String, sendToken: Int)
    case compactSucceeded(sessionId: String, sendToken: Int)
    case compactFailed(sessionId: String, message: String, sendToken: Int)
    case compactNow(sessionId: String)
    case retryCompaction
    case messageMoved(sessionId: String, destination: String, sentText: String, sendToken: Int)
    case sendFailed(
        sessionId: String,
        message: String,
        sendToken: Int,
        refusal: MaterialSendRefusalKind? = nil,
        recallRefusal: ConversationRecallBlockReason? = nil,
        preserveClientMessageId: Bool = true,
        isUncertainOutcome: Bool = false
    )
    case interruptSession
    case sessionInterrupted(sessionId: String)
    case interruptFailed(sessionId: String, message: String)
    case stopSubagent(
        itemId: String,
        sessionScope: MobileScope?,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        connectionAllowsControl: Bool = true
    )
    case subagentStopAccepted(
        sessionId: String,
        itemId: String,
        controlId: String,
        status: SubagentStopStatus
    )
    case subagentStopFailed(
        sessionId: String,
        itemId: String,
        controlId: String,
        code: String?,
        message: String
    )
    case toggleQuestionOption(requestId: String, questionId: String, optionId: String)
    case updateQuestionText(requestId: String, questionId: String, text: String)
    case answerQuestion(requestId: String)
    case dismissQuestion(requestId: String)
    case questionSettled(sessionId: String, requestId: String, cancelled: Bool = false)
    case questionFailed(sessionId: String, requestId: String, code: String?, message: String, isUncertainOutcome: Bool = false)
    case beginQuestionOutcomeCheck(requestId: String)
    case questionOutcomeChecked(sessionId: String, requestId: String, result: SessionQuestionOutcomeCheckResult)
    case realtimeProgress(turnId: String? = nil, label: String?)
    case realtimeTerminal(turnId: String? = nil)
    case realtimeDeleted(sessionId: String)
    case realtimeSubagentUpdated(sessionId: String, subagent: SessionObservedSubagent)
    case realtimeFollowupsUpdated(sessionId: String, followups: SessionFollowups?)
    case realtimeAutonomyUpdated(sessionId: String, autonomy: SessionAutonomy)
    case realtimePinnedUpdated(sessionId: String, pinnedAt: String?)
    case cycleFollowupSuggestion(delta: Int)
    case dismissFollowupSuggestion
    case realtimeDisconnected(sessionId: String)
    case clearSubagentControls
    case resetForConnectionChange
    case loadEarlierTurns
    case earlierTurnsLoaded(sessionId: String, cursor: String, olderMessages: [ProjectSessionMessage], hasMoreTurns: Bool, earlierTurns: Int, nextOldestTurnId: String?)
    case earlierTurnsFailed(sessionId: String, cursor: String, message: String)
}

public enum ProjectSessionEffect: Sendable, Equatable {
    case fetchSession(sessionId: String, generation: Int)
    case fetchEarlierTurns(sessionId: String, beforeTurnId: String)
    case compactSession(sessionId: String, focus: String?, sendToken: Int)
    case postMessage(
        sessionId: String,
        text: String,
        sendToken: Int,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        clientMessageId: String
    )
    case postMessageWithMaterial(
        sessionId: String,
        text: String,
        sendToken: Int,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        materialRef: MaterialRef,
        clientMessageId: String
    )
    case postMessageWithRecall(
        sessionId: String,
        text: String,
        sendToken: Int,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        materialRef: MaterialRef? = nil,
        quoteRefs: [QuoteRef],
        clientMessageId: String
    )
    case postInterruptSession(sessionId: String)
    case postSendQueuedNow(sessionId: String, messageId: String)
    case deleteQueuedMessage(sessionId: String, messageId: String, restoredText: String, attachmentCount: Int = 0)
    case postStopSubagent(sessionId: String, itemId: String, controlId: String)
    case cancelPendingStopSubagents
    case postQuestionResponse(sessionId: String, requestId: String, response: SessionQuestionResponse)
    case clearRealtimeConnectionId
}

public struct ProjectSessionPollPolicy: Sendable, Equatable {
    public let activeIntervalSeconds: TimeInterval
    public let idleIntervalSeconds: TimeInterval
    public let maxActivePolls: Int

    public init(
        activeIntervalSeconds: TimeInterval = 2,
        idleIntervalSeconds: TimeInterval = 5,
        maxActivePolls: Int = 310
    ) {
        self.activeIntervalSeconds = activeIntervalSeconds
        self.idleIntervalSeconds = idleIntervalSeconds
        self.maxActivePolls = maxActivePolls
    }

    public static let `default` = ProjectSessionPollPolicy()

    public func nextStep(isActiveTurn: Bool, activePolls: Int) -> (delaySeconds: TimeInterval, nextActivePolls: Int) {
        if isActiveTurn && activePolls < maxActivePolls {
            return (activeIntervalSeconds, activePolls + 1)
        }
        return (idleIntervalSeconds, isActiveTurn ? activePolls : 0)
    }
}

public struct ProjectSessionReducer: MviReducer {
    public init() {}

    public func reduce(
        state: ProjectSessionState,
        intent: ProjectSessionIntent
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        switch intent {
        case .open(let sessionId, let projectName, let cachedSession):
            let switchingSession = next.sessionId != sessionId
            if switchingSession {
                next.compactedSessionId = nil
                if !next.sessionId.isEmpty {
                    let currentDraft = ComposerDraftSnapshot(
                        text: next.composerText,
                        attachments: next.attachments,
                        attachedMaterial: next.attachedMaterial
                    )
                    if currentDraft.hasDraftState {
                        next.draftsBySessionId[next.sessionId] = currentDraft
                    } else {
                        next.draftsBySessionId.removeValue(forKey: next.sessionId)
                    }
                    if next.questionDrafts.isEmpty {
                        next.questionDraftsBySessionId.removeValue(forKey: next.sessionId)
                    } else {
                        next.questionDraftsBySessionId[next.sessionId] = next.questionDrafts
                    }
                    if next.questionPhases.isEmpty {
                        next.questionPhasesBySessionId.removeValue(forKey: next.sessionId)
                    } else {
                        next.questionPhasesBySessionId[next.sessionId] = next.questionPhases
                    }
                }
                let restored = next.draftsBySessionId[sessionId] ?? .empty
                next.sessionId = sessionId
                next.projectName = projectName
                next.movedSession = nil
                next.failoverNotice = nil
                next.failoverRetryPayload = nil
                next.activeRetryFailoverNotice = nil
                next.activeRetryFailoverPayload = nil
                next.activeSendPreservesDraft = false
                next.realtimeOverviewRevision = 0
                next.session = cachedSession
                next.messages = []
                next.earlierTurnsState = .idle(hasMore: false, earlierCount: 0)
                next.oldestTurnId = nil
                next.inFlightEarlierTurnsCursor = nil
                next.reportedTodoLists = []
                next.supplements = nil
                next.activeTodoPlan = nil
                next.observedSubagents = []
                next.activityCards = []
                next.completionChecks = []
                next.automaticReturns = []
                next.subagentStopPhases = [:]
                next.expiredSubagentControlIds = []
                next.userQuestions = []
                next.questionDrafts = next.questionDraftsBySessionId[sessionId] ?? [:]
                next.questionPhases = next.questionPhasesBySessionId[sessionId] ?? [:]
                next.followups = nil
                next.dismissedFollowupItemId = nil
                next.followupIndex = 0
                next.isRealtimeConnected = true
                next.isOffline = false
                next.isDeleted = false
                next.accessState = .accessible
                next.queuedMessages = []
                next.queueActionMessageId = nil
                next.heldQueuedMessageIds = []
                next.queueNotice = nil
                next.pendingQueueSendNowWasActive = nil
                next.composerText = restored.text
                next.attachments = restored.attachments
                next.attachedMaterial = restored.attachedMaterial
                next.materialSendRefusal = nil
                next.attachedQuotes = []
                next.recallSendRefusal = nil
                next.selectedModel = nil
                next.activeSendModel = nil
                next.activeSendToken = nil
                next.activeSendIsChoice = false
                next.activeSendDefaultReset = false
                next.lastChoiceSendFailure = nil
                next.isSending = false
                next.isContextHandoffInFlight = false
                next.isInterrupting = false
                next.isAwaitingReply = false
                next.awaitingReplyBaselineCount = nil
                next.awaitingReplyIdlePolls = 0
                next.sendingAttachmentCount = 0
                next.liveProgressLabel = nil
                next.turnStartedAt = nil
                next.activeTurnId = nil
                next.livenessGuard = ProgressLivenessGuard()
                next.earlierTurnsState = .idle(hasMore: false, earlierCount: 0)
                next.oldestTurnId = nil
                next.inFlightEarlierTurnsCursor = nil
            } else {
                if !projectName.isEmpty { next.projectName = projectName }
                if next.session == nil, let cachedSession { next.session = cachedSession }
                Self.stripSubagentControlsOnly(in: &next)
            }
            next.hasPendingResync = false
            next.loadGeneration += 1
            next.isFetching = true
            next.isLoading = next.messages.isEmpty
            next.errorMessage = nil
            let effects: [ProjectSessionEffect] = switchingSession
                ? [.cancelPendingStopSubagents, .fetchSession(sessionId: sessionId, generation: next.loadGeneration)]
                : [.fetchSession(sessionId: sessionId, generation: next.loadGeneration)]
            return ReduceResult(state: next, effects: effects)

        case .refresh:
            guard !next.sessionId.isEmpty, !next.isFetching else { return ReduceResult(state: next) }
            next.hasPendingResync = false
            next.loadGeneration += 1
            next.isFetching = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])

        case .forceRefresh:
            guard !next.sessionId.isEmpty else { return ReduceResult(state: next) }
            next.hasPendingResync = false
            next.loadGeneration += 1
            next.isFetching = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])

        case .realtimeResync, .realtimeChanged:
            if intent == .realtimeResync {
                next.failoverNotice = nil
                next.failoverRetryPayload = nil
                next.activeRetryFailoverNotice = nil
                next.activeRetryFailoverPayload = nil
            }
            guard !next.sessionId.isEmpty else { return ReduceResult(state: next) }
            next.isRealtimeConnected = true
            next.realtimeOverviewRevision &+= 1
            Self.stripSubagentControlsOnly(in: &next)
            if next.isFetching {
                next.hasPendingResync = true
                return ReduceResult(state: next)
            }
            next.hasPendingResync = false
            next.loadGeneration += 1
            next.isFetching = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])

        case .loaded(let detail, let generation):
            guard generation == next.loadGeneration,
                  next.sessionId.isEmpty || detail.session.id == next.sessionId else {
                return ReduceResult(state: next)
            }
            next.isFetching = false
            next.isLoading = false
            next.isOffline = false
            next.isDeleted = false
            next.accessState = .accessible
            next.errorMessage = nil
            let previousSession = next.session
            next.queuedMessages = detail.queuedMessages
            next.heldQueuedMessageIds = next.heldQueuedMessageIds.intersection(Set(detail.queuedMessages.map(\.id)))
            if detail.queuedMessages.isEmpty {
                next.queueNotice = nil
            } else if previousSession?.isArchived == true,
                      !detail.session.isArchived,
                      !detail.session.isActiveTurn {
                next.queueNotice = QueuedMessageUnarchiveNotice.messageKo(for: detail.queuedMessages)
            }
            let sameAfRun = next.session?.afRun != nil && next.session?.afRun == detail.session.afRun
            let resolvedCardState: CardState?
            if detail.hasResolvedCardState || detail.session.linkedCardState != nil {
                resolvedCardState = detail.session.linkedCardState
            } else if sameAfRun {
                resolvedCardState = next.session?.linkedCardState
            } else {
                resolvedCardState = nil
            }
            next.session = resolvedCardState == detail.session.linkedCardState
                ? detail.session
                : detail.session.withLinkedCardState(resolvedCardState)
            if detail.session.isArchived {
                next.failoverNotice = nil
                next.failoverRetryPayload = nil
                next.activeRetryFailoverNotice = nil
                next.activeRetryFailoverPayload = nil
            }
            let remoteModelChanged = previousSession.map {
                $0.provider != detail.session.provider
                    || $0.model != detail.session.model
                    || $0.serviceTier != detail.session.serviceTier
            } ?? false
            if !next.isSending, remoteModelChanged {
                next.selectedModel = nil
            } else if next.selectedModel?.isDefaultReset == true,
                      let provider = detail.session.provider?.trimmingCharacters(in: .whitespacesAndNewlines),
                      !provider.isEmpty,
                      provider != next.selectedModel?.provider {
                next.selectedModel = ComposerModel.defaultReset(provider: provider)
            }
            let incomingIds = Set(detail.messages.map(\.id))
            let preservedEarlierPrefix: [ProjectSessionMessage] = {
                guard !next.messages.isEmpty,
                      !detail.messages.isEmpty,
                      let overlapIndex = next.messages.firstIndex(where: { incomingIds.contains($0.id) }),
                      overlapIndex > 0 else {
                    return []
                }
                return Array(next.messages[..<overlapIndex])
            }()
            if !preservedEarlierPrefix.isEmpty {
                next.messages = preservedEarlierPrefix + detail.messages
            } else {
                next.messages = detail.messages
                if next.inFlightEarlierTurnsCursor == nil {
                    if detail.hasMoreTurns {
                        next.earlierTurnsState = .idle(hasMore: true, earlierCount: detail.earlierTurns)
                    } else if !detail.messages.isEmpty {
                        next.earlierTurnsState = .end
                    } else {
                        next.earlierTurnsState = .idle(hasMore: false, earlierCount: 0)
                    }
                    next.oldestTurnId = detail.oldestTurnId ?? detail.messages.first(where: { $0.turnId?.isEmpty == false })?.turnId
                }
            }
            if let pendingLabel = detail.pendingToolProgressLabel, !pendingLabel.isEmpty, next.session?.isActiveTurn == true {
                next.liveProgressLabel = pendingLabel
            }
            if let entry = next.compactionStatusBySessionId[detail.session.id] {
                if entry.isDoneSuperseded(by: detail.messages) {
                    next.compactionStatusBySessionId.removeValue(forKey: detail.session.id)
                    if next.compactedSessionId == detail.session.id {
                        next.compactedSessionId = nil
                    }
                } else if case .busy(let pendingToken) = entry.phase, !entry.anchorCaptured {
                    next.compactionStatusBySessionId[detail.session.id] = SessionCompactionStatus(
                        phase: .busy(sendToken: pendingToken),
                        focus: entry.focus,
                        anchorMessageId: detail.messages.last { $0.turnState.isSent }?.id,
                        anchorCaptured: true
                    )
                }
            }
            next.loads += 1
            next.reportedTodoLists = detail.reportedTodoLists
            if next.followups?.itemId != detail.followups?.itemId {
                next.followupIndex = 0
            }
            next.followups = detail.followups
            next.activeTodoPlan = detail.activeTodoPlan
            next.supplements = detail.supplements
            next.activityCards = detail.activityCards
            next.replaceQuestions(with: detail.userQuestions)
            next.completionChecks = detail.completionChecks
            next.automaticReturns = detail.automaticReturns
            Self.reconcileObservedSubagents(in: &next, incoming: detail.observedSubagents, sessionId: detail.session.id)
            let sentMessages = detail.messages.filter { $0.turnState.isSent }
            if next.session?.isActiveTurn == true {
                next.isAwaitingReply = false
                next.awaitingReplyBaselineCount = nil
                next.awaitingReplyIdlePolls = 0
                if let startedAt = detail.activeTurnStartedAt {
                    next.turnStartedAt = startedAt
                } else if next.turnStartedAt == nil {
                    let latestUserDate = sentMessages.last?.role == .user ? sentMessages.last?.createdAt : nil
                    next.turnStartedAt = latestUserDate ?? Date()
                }
                next.activeTurnId = detail.activeTurnId
            } else if next.isAwaitingReply {
                let baseline = next.awaitingReplyBaselineCount ?? 0
                let movedPastSend = next.awaitingReplyBaselineMessageId.map { sentMessages.last?.id != $0 } ?? false
                let hasNewNonUserReply = (sentMessages.count > baseline || movedPastSend)
                    && (sentMessages.last?.role != .user || sentMessages.last?.isError == true)
                let reachedGraceLimit = (next.awaitingReplyIdlePolls + 1) >= ProjectSessionState.maxAwaitingReplyIdlePolls
                if detail.session.isTerminalStatus || hasNewNonUserReply || reachedGraceLimit {
                    next.isAwaitingReply = false
                    next.awaitingReplyBaselineCount = nil
                    next.awaitingReplyIdlePolls = 0
                    next.liveProgressLabel = nil
                    next.turnStartedAt = nil
                    next.activeTurnId = nil
                } else {
                    next.awaitingReplyIdlePolls += 1
                    next.liveProgressLabel = nil
                }
            } else {
                next.liveProgressLabel = nil
                next.turnStartedAt = nil
                next.activeTurnId = nil
            }
            if next.hasPendingResync, !next.sessionId.isEmpty {
                next.hasPendingResync = false
                next.loadGeneration += 1
                next.isFetching = true
                return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])
            }
            return ReduceResult(state: next)

        case .loadFailed(let message, let generation):
            guard generation == next.loadGeneration else {
                return ReduceResult(state: next)
            }
            next.isFetching = false
            next.isLoading = false
            next.errorMessage = message
            next.isOffline = UserFacingCopy.isConnectionErrorMessage(message)
            if next.hasPendingResync, !next.sessionId.isEmpty {
                next.hasPendingResync = false
                next.loadGeneration += 1
                next.isFetching = true
                return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])
            }
            return ReduceResult(state: next)

        case .loadUnavailable(let statusCode, let code, _, let generation):
            guard generation == next.loadGeneration else {
                return ReduceResult(state: next)
            }
            next.isFetching = false
            next.isLoading = false
            next.isOffline = false
            next.errorMessage = nil
            next.accessState = .unavailable(statusCode: statusCode, code: code)
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.isSending = false
            next.isInterrupting = false
            if next.hasPendingResync, !next.sessionId.isEmpty {
                next.hasPendingResync = false
            }
            return ReduceResult(state: next)

        case .sendQueuedMessageNow(let messageId):
            guard !next.sessionId.isEmpty,
                  !next.accessState.isUnavailable,
                  !next.isOffline,
                  next.queueActionMessageId == nil,
                  next.queuedMessages.contains(where: { $0.id == messageId }) else {
                return ReduceResult(state: next)
            }
            if let blocked = QueuedMessageBlock.resolve(messageId, in: next.queuedMessages).statusKo {
                next.queueNotice = blocked
                return ReduceResult(state: next)
            }
            next.queueActionMessageId = messageId
            next.pendingQueueSendNowWasActive = next.session?.isActiveTurn == true || next.isAwaitingReply
            next.queueNotice = nil
            return ReduceResult(state: next, effects: [.postSendQueuedNow(sessionId: next.sessionId, messageId: messageId)])

        case .holdQueuedMessage(let messageId):
            guard next.queuedMessages.contains(where: { $0.id == messageId }),
                  QueuedMessageBlock.resolve(messageId, in: next.queuedMessages) == .open else {
                return ReduceResult(state: next)
            }
            if next.heldQueuedMessageIds.contains(messageId) {
                next.heldQueuedMessageIds.remove(messageId)
            } else {
                next.heldQueuedMessageIds.insert(messageId)
            }
            return ReduceResult(state: next)

        case .cancelQueuedMessage(let messageId):
            guard !next.sessionId.isEmpty,
                  !next.accessState.isUnavailable,
                  !next.isOffline,
                  next.queueActionMessageId == nil,
                  let target = next.queuedMessages.first(where: { $0.id == messageId }) else {
                return ReduceResult(state: next)
            }
            if target.isParkedByHost {
                next.queueNotice = QueuedMessageBlock.parked.statusKo
                return ReduceResult(state: next)
            }
            next.queueActionMessageId = messageId
            next.queueNotice = nil
            return ReduceResult(
                state: next,
                effects: [.deleteQueuedMessage(sessionId: next.sessionId, messageId: messageId, restoredText: target.text, attachmentCount: target.attachmentCount)]
            )

        case .queuedMessageSentNow(let sid, let messageId, let remaining):
            guard next.sessionId == sid else { return ReduceResult(state: next) }
            next.queueActionMessageId = nil
            next.heldQueuedMessageIds.remove(messageId)
            if let remaining {
                next.queuedMessages = remaining
            } else {
                next.queuedMessages.removeAll { $0.id == messageId }
            }
            let wasActive = next.pendingQueueSendNowWasActive
                ?? (next.session?.isActiveTurn == true || next.isAwaitingReply)
            next.pendingQueueSendNowWasActive = nil
            next.isAwaitingReply = true
            next.awaitingReplyBaselineCount = next.sentMessageCount
            next.awaitingReplyBaselineMessageId = next.lastSentMessage?.id
            next.awaitingReplyIdlePolls = 0
            next.turnStartedAt = Date()
            next.activeTurnId = nil
            next.observedSubagents = []
            next.subagentStopPhases = [:]
            next.expiredSubagentControlIds = []
            next.liveProgressLabel = nil
            next.queueNotice = wasActive ? "하던 답을 멈추고 보냈어요" : "지금 보냈어요"
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: sid, generation: next.loadGeneration)])

        case .queuedMessageCancelled(let sid, let messageId, let restoredText, let attachmentCount, let remaining):
            guard next.sessionId == sid else { return ReduceResult(state: next) }
            next.queueActionMessageId = nil
            next.heldQueuedMessageIds.remove(messageId)
            if let remaining {
                next.queuedMessages = remaining
            } else {
                next.queuedMessages.removeAll { $0.id == messageId }
            }
            let trimmedRestored = restoredText.trimmingCharacters(in: .whitespacesAndNewlines)
            if !trimmedRestored.isEmpty {
                let current = next.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
                next.composerText = current.isEmpty ? restoredText : "\(next.composerText)\n\(restoredText)"
                let draft = ComposerDraftSnapshot(
                    text: next.composerText,
                    attachments: next.attachments,
                    attachedMaterial: next.attachedMaterial
                )
                if draft.hasDraftState {
                    next.draftsBySessionId[sid] = draft
                }
                if attachmentCount > 0 {
                    next.queueNotice = "글만 입력창에 돌려놨어요. 첨부파일 \(attachmentCount)개는 다시 붙여 주세요."
                }
            } else if attachmentCount > 0 {
                next.queueNotice = "기다리던 말을 취소했어요. 첨부파일 \(attachmentCount)개는 입력창에 복원되지 않아요."
            } else {
                next.queueNotice = "기다리던 말을 취소했어요."
            }
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: sid, generation: next.loadGeneration)])

        case .queuedMessageActionFailed(let sid, let messageId, let code, let message):
            guard next.sessionId == sid else { return ReduceResult(state: next) }
            next.queueActionMessageId = nil
            next.pendingQueueSendNowWasActive = nil
            let normalized = code?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            if normalized == "already_sent" {
                next.queuedMessages.removeAll { $0.id == messageId }
                next.heldQueuedMessageIds.remove(messageId)
                next.queueNotice = "이미 보냈거나 지워진 말이에요."
                next.loadGeneration += 1
                next.isFetching = true
                return ReduceResult(state: next, effects: [.fetchSession(sessionId: sid, generation: next.loadGeneration)])
            }
            if normalized == "owner_required" {
                next.queueNotice = "이 말은 컴퓨터에서만 바꾸거나 지울 수 있어요."
                return ReduceResult(state: next)
            }
            if let unavailable = SessionAccessDeniedError.classify(statusCode: nil, code: normalized) {
                next.accessState = unavailable
                next.errorMessage = nil
                return ReduceResult(state: next)
            }
            next.queueNotice = message
            return ReduceResult(state: next)

        case .selectModel(let model):
            next.selectedModel = model
            return ReduceResult(state: next)

        case .setContextHandoffInFlight(let inFlight):
            next.isContextHandoffInFlight = inFlight
            return ReduceResult(state: next)

        case .contextHandoffSucceeded(let updatedSession, let handoff, let noticeItem):
            guard next.sessionId == updatedSession.id else {
                return ReduceResult(state: next)
            }
            next.isContextHandoffInFlight = false
            next.selectedModel = nil
            next.errorMessage = nil
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            let mergedSession = updatedSession.contextHandoff == nil
                ? updatedSession.withContextHandoff(handoff)
                : updatedSession
            let resolvedCardState = mergedSession.linkedCardState ?? (
                next.session?.afRun != nil && next.session?.afRun == mergedSession.afRun
                    ? next.session?.linkedCardState
                    : nil
            )
            next.session = resolvedCardState == mergedSession.linkedCardState
                ? mergedSession
                : mergedSession.withLinkedCardState(resolvedCardState)
            if let noticeItem, !next.messages.contains(where: { $0.id == noticeItem.id }) {
                next.messages.append(noticeItem)
            }
            return ReduceResult(state: next)

        case .updateComposer(let text):
            if text != next.composerText, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.composerText = text
            if !next.sessionId.isEmpty {
                let draft = ComposerDraftSnapshot(
                    text: text,
                    attachments: next.attachments,
                    attachedMaterial: next.attachedMaterial
                )
                if draft.hasDraftState {
                    next.draftsBySessionId[next.sessionId] = draft
                } else {
                    next.draftsBySessionId.removeValue(forKey: next.sessionId)
                }
            }
            return ReduceResult(state: next)

        case .updateAttachments(let attachments):
            if attachments != next.attachments, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.attachments = attachments
            if !next.sessionId.isEmpty {
                let draft = ComposerDraftSnapshot(
                    text: next.composerText,
                    attachments: attachments,
                    attachedMaterial: next.attachedMaterial
                )
                if draft.hasDraftState {
                    next.draftsBySessionId[next.sessionId] = draft
                } else {
                    next.draftsBySessionId.removeValue(forKey: next.sessionId)
                }
            }
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .attachMaterial(let material):
            if material != next.attachedMaterial, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.attachedMaterial = material
            next.materialSendRefusal = nil
            next.errorMessage = nil
            if !next.sessionId.isEmpty {
                next.draftsBySessionId[next.sessionId] = ComposerDraftSnapshot(
                    text: next.composerText,
                    attachments: next.attachments,
                    attachedMaterial: material
                )
            }
            return ReduceResult(state: next)

        case .clearAttachedMaterial:
            if next.attachedMaterial != nil, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.attachedMaterial = nil
            next.materialSendRefusal = nil
            if !next.sessionId.isEmpty {
                let draft = ComposerDraftSnapshot(
                    text: next.composerText,
                    attachments: next.attachments,
                    attachedMaterial: nil
                )
                if draft.hasDraftState {
                    next.draftsBySessionId[next.sessionId] = draft
                } else {
                    next.draftsBySessionId.removeValue(forKey: next.sessionId)
                }
            }
            return ReduceResult(state: next)

        case .adoptDraft(let sessionId, let draft):
            guard !sessionId.isEmpty else { return ReduceResult(state: next) }
            if next.sessionId == sessionId {
                next.composerText = draft.text
                next.attachments = draft.attachments
                next.attachedMaterial = draft.attachedMaterial
                if draft.attachedMaterial == nil { next.materialSendRefusal = nil }
            }
            if draft.hasDraftState {
                next.draftsBySessionId[sessionId] = draft
            } else {
                next.draftsBySessionId.removeValue(forKey: sessionId)
            }
            return ReduceResult(state: next)

        case .adoptSendingElsewhere(let sessionIds):
            next.sessionsSendingElsewhere = sessionIds
            return ReduceResult(state: next)

        case .reconcileSentDraft(let sessionId, let submission):
            Self.removeSentContent(submission, in: &next, sessionId: sessionId)
            return ReduceResult(state: next)

        case .dismissMaterialRefusal:
            next.materialSendRefusal = nil
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .attachQuote(let draft):
            next.recallSendRefusal = nil
            next.errorMessage = nil
            if let existingIndex = next.attachedQuotes.firstIndex(where: { $0.id == draft.id }) {
                if next.attachedQuotes[existingIndex] != draft, !next.sessionId.isEmpty {
                    next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
                }
                next.attachedQuotes[existingIndex] = draft
            } else if next.attachedQuotes.count >= ConversationRecallContract.maxQuoteRefs {
                next.recallSendRefusal = .recallBudgetExceeded
            } else {
                if !next.sessionId.isEmpty {
                    next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
                }
                next.attachedQuotes.append(draft)
            }
            return ReduceResult(state: next)

        case .removeQuote(let sessionId, let itemId):
            let beforeCount = next.attachedQuotes.count
            next.attachedQuotes.removeAll { $0.ref.sessionId == sessionId && $0.ref.itemId == itemId }
            if next.attachedQuotes.count != beforeCount, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.recallSendRefusal = nil
            return ReduceResult(state: next)

        case .clearAttachedQuotes:
            if !next.attachedQuotes.isEmpty, !next.sessionId.isEmpty {
                next.pendingClientMessageIdsBySessionId.removeValue(forKey: next.sessionId)
            }
            next.attachedQuotes = []
            next.recallSendRefusal = nil
            return ReduceResult(state: next)

        case .dismissRecallRefusal:
            next.recallSendRefusal = nil
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .reportRecallSendBlocked(let reason):
            next.recallSendRefusal = reason
            next.errorMessage = reason.userFacingMessageKo
            return ReduceResult(state: next)

        case .reportAttachmentError(let message):
            next.errorMessage = message
            return ReduceResult(state: next)

        case .sendMessage:
            let rawText = next.composerText
            let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            if next.isDeleted {
                next.errorMessage = "삭제된 대화에는 메시지를 보낼 수 없습니다."
                return ReduceResult(state: next)
            }
            if next.session?.isArchived == true {
                next.errorMessage = "보관된 대화에는 메시지를 보낼 수 없습니다."
                return ReduceResult(state: next)
            }
            guard !next.sessionId.isEmpty,
                  !next.accessState.isUnavailable,
                  (!trimmed.isEmpty || !next.attachments.isEmpty),
                  !next.isSendBusy else {
                return ReduceResult(state: next)
            }
            next.compactedSessionId = nil
            if let command = SessionCompactCommand(trimmed) {
                return Self.reduceCompact(command, text: trimmed, state: next)
            }
            if case .busy = next.compactionStatusBySessionId[next.sessionId]?.phase {
            } else {
                next.compactionStatusBySessionId.removeValue(forKey: next.sessionId)
            }
            next.nextSendToken += 1
            let token = next.nextSendToken
            let isDefaultReset = next.selectedModel?.isDefaultReset == true
            next.activeSendToken = token
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = isDefaultReset
            next.activeSendPreservesDraft = false
            next.activeSendModel = next.selectedModel
            next.isSending = true
            next.sendingAttachmentCount = next.attachments.count
            next.materialSendRefusal = nil
            next.recallSendRefusal = nil
            next.errorMessage = nil
            next.followups = nil
            next.followupIndex = 0
            let attachedRef = next.attachedMaterial?.ref
            let quoteRefs = ConversationRecallPolicy.canonicalizeQuoteRefs(next.attachedQuotes.map(\.ref))
            let effectiveText = attachedRef == nil ? trimmed : rawText
            let clientMessageId = Self.resolveDraftClientMessageId(
                in: &next,
                sessionId: next.sessionId,
                fingerprint: SessionSendFingerprint(
                    text: effectiveText,
                    attachmentIds: next.attachments.map(\.id),
                    materialRef: attachedRef,
                    quoteRefs: quoteRefs
                )
            )
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.lastSubmittedPayloadBySessionId[next.sessionId] = FailoverRetryPayload(
                text: effectiveText,
                model: next.selectedModel,
                attachments: next.attachments,
                materialRef: attachedRef,
                quoteRefs: quoteRefs,
                clientMessageId: clientMessageId
            )
            next.clientMessageIdsBySendToken[token] = clientMessageId
            next.pendingSubmissionsBySessionId[next.sessionId, default: []].append(
                PendingComposerSubmission(
                    sendToken: token,
                    text: effectiveText,
                    attachmentIds: Set(next.attachments.map(\.id)),
                    materialRef: attachedRef,
                    sentDefaultReset: isDefaultReset,
                    sentModel: next.selectedModel
                )
            )
            if !quoteRefs.isEmpty {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithRecall(
                            sessionId: next.sessionId,
                            text: effectiveText,
                            sendToken: token,
                            model: next.selectedModel,
                            attachments: next.attachments,
                            materialRef: attachedRef,
                            quoteRefs: quoteRefs,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            if let attachedRef {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithMaterial(
                            sessionId: next.sessionId,
                            text: rawText,
                            sendToken: token,
                            model: next.selectedModel,
                            attachments: next.attachments,
                            materialRef: attachedRef,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            return ReduceResult(
                state: next,
                effects: [
                    .postMessage(
                        sessionId: next.sessionId,
                        text: trimmed,
                        sendToken: token,
                        model: next.selectedModel,
                        attachments: next.attachments,
                        clientMessageId: clientMessageId
                    )
                ]
            )

        case .sendMessageWithVerifiedQuotes(let verifiedQuoteRefs):
            let rawText = next.composerText
            let trimmed = rawText.trimmingCharacters(in: .whitespacesAndNewlines)
            if next.isDeleted {
                next.errorMessage = "삭제된 대화에는 메시지를 보낼 수 없습니다."
                return ReduceResult(state: next)
            }
            if next.session?.isArchived == true {
                next.errorMessage = "보관된 대화에는 메시지를 보낼 수 없습니다."
                return ReduceResult(state: next)
            }
            let currentlyAttached = Set(next.attachedQuotes.map(\.ref))
            let consentedQuotes = verifiedQuoteRefs.filter { currentlyAttached.contains($0) }
            let canonicalQuotes = ConversationRecallPolicy.canonicalizeQuoteRefs(consentedQuotes)
            guard !next.sessionId.isEmpty,
                  !next.accessState.isUnavailable,
                  (!trimmed.isEmpty || !next.attachments.isEmpty),
                  !next.isSendBusy else {
                return ReduceResult(state: next)
            }
            next.compactedSessionId = nil
            if let command = SessionCompactCommand(trimmed) {
                return Self.reduceCompact(command, text: trimmed, state: next)
            }
            if case .busy = next.compactionStatusBySessionId[next.sessionId]?.phase {
            } else {
                next.compactionStatusBySessionId.removeValue(forKey: next.sessionId)
            }
            next.nextSendToken += 1
            let token = next.nextSendToken
            let isDefaultReset = next.selectedModel?.isDefaultReset == true
            next.activeSendToken = token
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = isDefaultReset
            next.activeSendPreservesDraft = false
            next.activeSendModel = next.selectedModel
            next.isSending = true
            next.sendingAttachmentCount = next.attachments.count
            next.materialSendRefusal = nil
            next.recallSendRefusal = nil
            next.errorMessage = nil
            next.followups = nil
            next.followupIndex = 0
            let attachedRef = next.attachedMaterial?.ref
            let effectiveText = attachedRef == nil ? trimmed : rawText
            let clientMessageId = Self.resolveDraftClientMessageId(
                in: &next,
                sessionId: next.sessionId,
                fingerprint: SessionSendFingerprint(
                    text: effectiveText,
                    attachmentIds: next.attachments.map(\.id),
                    materialRef: attachedRef,
                    quoteRefs: canonicalQuotes
                )
            )
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.lastSubmittedPayloadBySessionId[next.sessionId] = FailoverRetryPayload(
                text: effectiveText,
                model: next.selectedModel,
                attachments: next.attachments,
                materialRef: attachedRef,
                quoteRefs: canonicalQuotes,
                clientMessageId: clientMessageId
            )
            next.clientMessageIdsBySendToken[token] = clientMessageId
            next.pendingSubmissionsBySessionId[next.sessionId, default: []].append(
                PendingComposerSubmission(
                    sendToken: token,
                    text: effectiveText,
                    attachmentIds: Set(next.attachments.map(\.id)),
                    materialRef: attachedRef,
                    sentDefaultReset: isDefaultReset,
                    sentModel: next.selectedModel
                )
            )
            if !canonicalQuotes.isEmpty {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithRecall(
                            sessionId: next.sessionId,
                            text: effectiveText,
                            sendToken: token,
                            model: next.selectedModel,
                            attachments: next.attachments,
                            materialRef: attachedRef,
                            quoteRefs: canonicalQuotes,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            if let attachedRef {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithMaterial(
                            sessionId: next.sessionId,
                            text: rawText,
                            sendToken: token,
                            model: next.selectedModel,
                            attachments: next.attachments,
                            materialRef: attachedRef,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            return ReduceResult(
                state: next,
                effects: [
                    .postMessage(
                        sessionId: next.sessionId,
                        text: trimmed,
                        sendToken: token,
                        model: next.selectedModel,
                        attachments: next.attachments,
                        clientMessageId: clientMessageId
                    )
                ]
            )

        case .submitChoice(let text):
            return Self.reduceSubmitChoice(text, card: nil, in: next)

        case .submitChoiceForCard(let text, let messageId, let blockId):
            return Self.reduceSubmitChoice(text, card: (messageId: messageId, blockId: blockId), in: next)

        case .messageMoved(let sentSessionId, let destination, let sentText, let sendToken):
            return moved(
                state: state,
                sessionId: sentSessionId,
                destination: destination,
                sentText: sentText,
                sendToken: sendToken
            )

        case .messageSent(let sentSessionId, let sentText, let sendToken):
            let sentChoiceContext = next.pendingChoiceBySendToken.removeValue(forKey: sendToken)
            if let sentChoiceContext {
                next.submittedChoiceMessageIdsBySessionId[sentChoiceContext.sessionId, default: []].insert(sentChoiceContext.messageId)
                let storageKey = SessionChoiceOutcome.storageKey(
                    messageId: sentChoiceContext.messageId,
                    blockId: sentChoiceContext.blockId
                )
                next.choiceOutcomesBySessionId[sentChoiceContext.sessionId]?.removeValue(forKey: storageKey)
                if next.choiceOutcomesBySessionId[sentChoiceContext.sessionId]?.isEmpty == true {
                    next.choiceOutcomesBySessionId.removeValue(forKey: sentChoiceContext.sessionId)
                }
            }
            if let sentClientMessageId = next.clientMessageIdsBySendToken.removeValue(forKey: sendToken) {
                Self.forgetClientMessageId(sentClientMessageId, in: &next)
            }
            next.noteDelivery(sessionId: sentSessionId, sendToken: sendToken, destination: nil)
            let reconciledPending = Self.reconcileSubmittedSessionDraft(
                in: &next,
                sessionId: sentSessionId,
                sendToken: sendToken
            )
            let reconciledFromPending = reconciledPending != nil
            let matchesActiveSend = next.sessionId == sentSessionId && next.activeSendToken == sendToken
            let returnedToSameSessionMidSend = next.sessionId == sentSessionId
                && next.activeSendToken == nil
                && reconciledFromPending
            guard matchesActiveSend || returnedToSameSessionMidSend else {
                return ReduceResult(state: next)
            }
            let sentDefaultReset = reconciledPending?.sentDefaultReset
                ?? (matchesActiveSend && next.activeSendDefaultReset)
            let sentModel = reconciledPending?.sentModel ?? (matchesActiveSend ? next.activeSendModel : nil)
            let preservesDraft = matchesActiveSend && next.activeSendPreservesDraft
            next.activeSendToken = nil
            if matchesActiveSend {
                next.activeSendDefaultReset = false
                next.activeSendPreservesDraft = false
                next.activeSendModel = nil
                next.activeRetryFailoverNotice = nil
                next.activeRetryFailoverPayload = nil
            }
            next.isSending = false
            if sentDefaultReset {
                if !preservesDraft, next.selectedModel?.isDefaultReset == true {
                    next.selectedModel = nil
                }
                if let currentSession = next.session {
                    next.session = currentSession
                        .withModel(ComposerModel.defaultModelId)
                        .withServiceTier(nil)
                }
            } else if let sentModel, preservesDraft || next.selectedModel == sentModel {
                if !preservesDraft, next.selectedModel == sentModel {
                    next.selectedModel = nil
                }
                if let currentSession = next.session {
                    let resolvedTier: String?
                    if let tier = ModelServiceTier.normalizedSelectedId(sentModel.serviceTier) {
                        resolvedTier = tier
                    } else if sentModel.clearServiceTier {
                        resolvedTier = nil
                    } else {
                        resolvedTier = currentSession.serviceTier
                    }
                    let sentProvider = sentModel.provider.trimmingCharacters(in: .whitespacesAndNewlines)
                    let sentAccountId = sentModel.accountId.trimmingCharacters(in: .whitespacesAndNewlines)
                    let sentModelId = sentModel.model.trimmingCharacters(in: .whitespacesAndNewlines)
                    let sentEffort = sentModel.effort?.trimmingCharacters(in: .whitespacesAndNewlines)
                    let changedIdentity = (!sentProvider.isEmpty && sentProvider != currentSession.provider)
                        || (!sentAccountId.isEmpty && sentAccountId != currentSession.accountId)
                        || (!sentModelId.isEmpty && sentModelId != currentSession.model)
                    let resolvedEffort: String?
                    if let sentEffort, !sentEffort.isEmpty {
                        resolvedEffort = sentEffort
                    } else if sentModel.clearEffort || changedIdentity {
                        resolvedEffort = nil
                    } else {
                        resolvedEffort = currentSession.effort
                    }
                    next.session = currentSession.withModelSelection(
                        provider: sentProvider.isEmpty ? currentSession.provider : sentProvider,
                        accountId: sentAccountId.isEmpty ? currentSession.accountId : sentAccountId,
                        model: sentModelId.isEmpty ? currentSession.model : sentModelId,
                        effort: resolvedEffort,
                        serviceTier: resolvedTier
                    )
                }
            }
            next.isAwaitingReply = true
            next.awaitingReplyBaselineCount = next.sentMessageCount
            next.awaitingReplyBaselineMessageId = next.lastSentMessage?.id
            next.awaitingReplyIdlePolls = 0
            next.turnStartedAt = Date()
            next.activeTurnId = nil
            next.liveProgressLabel = nil
            next.hasPendingResync = false
            next.sendingAttachmentCount = 0
            if !next.activeSendIsChoice && !preservesDraft {
                next.attachedQuotes = []
                next.recallSendRefusal = nil
            }
            next.errorMessage = nil
            if next.activeSendIsChoice {
                next.confirmedChoiceCount += 1
                next.lastChoiceSendFailure = nil
            } else if !reconciledFromPending && !preservesDraft {
                if next.composerText.trimmingCharacters(in: .whitespacesAndNewlines) == sentText {
                    next.composerText = ""
                }
                next.attachments = []
                if !next.sessionId.isEmpty {
                    let remaining = ComposerDraftSnapshot(text: next.composerText, attachments: next.attachments)
                    if remaining.hasContent {
                        next.draftsBySessionId[next.sessionId] = remaining
                    } else {
                        next.draftsBySessionId.removeValue(forKey: next.sessionId)
                    }
                }
            }
            next.activeSendIsChoice = false
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: sentSessionId, generation: next.loadGeneration)])

        case .compactSucceeded(let compactedSessionId, let sendToken):
            _ = Self.reconcileSubmittedSessionDraft(in: &next, sessionId: compactedSessionId, sendToken: sendToken)
            if let existing = next.compactionStatusBySessionId[compactedSessionId],
               case .busy(let pendingToken) = existing.phase,
               pendingToken == sendToken {
                let anchor = existing.anchorCaptured
                    ? (messageId: existing.anchorMessageId, captured: true)
                    : Self.currentCompactionAnchor(in: next, sessionId: compactedSessionId)
                next.compactionStatusBySessionId[compactedSessionId] = SessionCompactionStatus(
                    phase: .done,
                    focus: existing.focus,
                    anchorMessageId: anchor.messageId,
                    anchorCaptured: anchor.captured
                )
            }
            guard next.sessionId == compactedSessionId, next.activeSendToken == sendToken else {
                return ReduceResult(state: next)
            }
            next.activeSendToken = nil
            next.isSending = false
            next.errorMessage = nil
            next.compactedSessionId = compactedSessionId
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: compactedSessionId, generation: next.loadGeneration)])

        case .compactFailed(let failedSessionId, let message, let sendToken):
            Self.clearPendingSessionSubmission(in: &next, sessionId: failedSessionId, sendToken: sendToken)
            if case .busy(let pendingToken) = next.compactionStatusBySessionId[failedSessionId]?.phase,
               pendingToken == sendToken {
                let focus = next.compactionStatusBySessionId[failedSessionId]?.focus
                next.compactionStatusBySessionId[failedSessionId] = SessionCompactionStatus(
                    phase: .failed(message: message),
                    focus: focus
                )
            }
            guard next.sessionId == failedSessionId, next.activeSendToken == sendToken else {
                return ReduceResult(state: next)
            }
            next.activeSendToken = nil
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = false
            next.activeSendPreservesDraft = false
            next.activeSendModel = nil
            next.isSending = false
            next.sendingAttachmentCount = 0
            return ReduceResult(state: next)

        case .compactNow(let targetSessionId):
            guard !targetSessionId.isEmpty,
                  next.sessionId == targetSessionId,
                  !targetSessionId.hasPrefix("bot:"),
                  !targetSessionId.hasPrefix("room:"),
                  !next.isOffline,
                  !next.isDeleted,
                  !next.accessState.isUnavailable,
                  next.session?.isArchived != true,
                  !next.isSendBusy,
                  !next.isTurnInFlight else {
                return ReduceResult(state: next)
            }
            return Self.startCompaction(focus: nil, pendingText: nil, state: next)

        case .retryCompaction:
            guard !next.sessionId.isEmpty,
                  !next.isOffline,
                  !next.isDeleted,
                  !next.accessState.isUnavailable,
                  next.session?.isArchived != true,
                  !next.isSendBusy,
                  !next.isTurnInFlight else {
                return ReduceResult(state: next)
            }
            let current = next.compactionStatusBySessionId[next.sessionId]
            switch current?.phase {
            case .failed, .interrupted:
                break
            default:
                return ReduceResult(state: next)
            }
            return Self.startCompaction(focus: current?.focus, pendingText: nil, state: next)

        case .sendFailed(let failedSessionId, let message, let sendToken, let refusal, let recallRefusal, let preserveClientMessageId, let isUncertainOutcome):
            let failedChoiceContext = next.pendingChoiceBySendToken.removeValue(forKey: sendToken)
            Self.clearPendingSessionSubmission(in: &next, sessionId: failedSessionId, sendToken: sendToken)
            if let sentClientMessageId = next.clientMessageIdsBySendToken.removeValue(forKey: sendToken),
               !preserveClientMessageId {
                Self.forgetClientMessageId(sentClientMessageId, in: &next)
            }
            if let failedChoiceContext {
                let storageKey = SessionChoiceOutcome.storageKey(
                    messageId: failedChoiceContext.messageId,
                    blockId: failedChoiceContext.blockId
                )
                next.choiceOutcomesBySessionId[failedChoiceContext.sessionId, default: [:]][storageKey] = SessionChoiceOutcome(
                    messageId: failedChoiceContext.messageId,
                    blockId: failedChoiceContext.blockId,
                    submittedText: failedChoiceContext.submittedText,
                    clientMessageId: failedChoiceContext.clientMessageId,
                    isUncertain: isUncertainOutcome,
                    checkState: .idle,
                    message: isUncertainOutcome ? SessionQuestionOutcomeCopy.uncertainNotice : message,
                    isFailure: true
                )
            }
            guard next.sessionId == failedSessionId, next.activeSendToken == sendToken else {
                return ReduceResult(state: next)
            }
            let wasChoice = next.activeSendIsChoice || failedChoiceContext != nil
            let wasPreservingDraft = next.activeSendPreservesDraft
            let retryNoticeToRestore = next.activeRetryFailoverNotice
            let retryPayloadToRestore = next.activeRetryFailoverPayload
            next.activeSendToken = nil
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = false
            next.activeSendPreservesDraft = false
            next.activeSendModel = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.isSending = false
            next.sendingAttachmentCount = 0
            if wasPreservingDraft {
                next.failoverNotice = retryNoticeToRestore
                next.failoverRetryPayload = retryPayloadToRestore
            }
            if wasChoice {
                next.lastChoiceSendFailure = SessionChoiceSendFailure(
                    sendToken: sendToken,
                    message: message,
                    isUncertainOutcome: isUncertainOutcome
                )
            } else {
                next.materialSendRefusal = refusal
                next.recallSendRefusal = recallRefusal
                next.errorMessage = message
            }
            return ReduceResult(state: next)

        case .interruptSession:
            guard !next.sessionId.isEmpty, !next.isInterrupting else {
                return ReduceResult(state: next)
            }
            next.isInterrupting = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.postInterruptSession(sessionId: next.sessionId)])

        case .sessionInterrupted(let interruptedSessionId):
            guard next.sessionId == interruptedSessionId else {
                return ReduceResult(state: next)
            }
            next.isInterrupting = false
            next.isAwaitingReply = false
            next.awaitingReplyBaselineCount = nil
            next.awaitingReplyIdlePolls = 0
            next.liveProgressLabel = nil
            next.turnStartedAt = nil
            next.activeTurnId = nil
            next.errorMessage = nil
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: interruptedSessionId, generation: next.loadGeneration)])

        case .interruptFailed(let failedSessionId, let message):
            guard next.sessionId == failedSessionId else {
                return ReduceResult(state: next)
            }
            next.isInterrupting = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .stopSubagent(let itemId, let sessionScope, let estopActive, let hostMode, let connectionAllowsControl):
            guard !next.sessionId.isEmpty,
                  let child = next.observedSubagents.first(where: { $0.id == itemId }),
                  next.canStopSubagent(
                      child,
                      sessionScope: sessionScope,
                      estopActive: estopActive,
                      hostMode: hostMode,
                      connectionAllowsControl: connectionAllowsControl
                  ),
                  let controlId = child.effectiveControlId else {
                return ReduceResult(state: next)
            }
            next.subagentStopPhases[itemId] = .stopping(controlId: controlId)
            return ReduceResult(
                state: next,
                effects: [.postStopSubagent(sessionId: next.sessionId, itemId: itemId, controlId: controlId)]
            )

        case .subagentStopAccepted(let acceptedSessionId, let itemId, let controlId, let status):
            guard next.sessionId == acceptedSessionId else {
                return ReduceResult(state: next)
            }
            Self.recordExpiredControlId(controlId, in: &next)
            Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
            guard case .stopping(let activeControlId) = next.subagentStopPhases[itemId],
                  activeControlId == controlId else {
                return ReduceResult(state: next)
            }
            next.subagentStopPhases[itemId] = (status == .requested) ? .requested : .unknown
            return ReduceResult(state: next)

        case .subagentStopFailed(let failedSessionId, let itemId, let controlId, let code, let message):
            guard next.sessionId == failedSessionId else {
                return ReduceResult(state: next)
            }
            guard case .stopping(let activeControlId) = next.subagentStopPhases[itemId],
                  activeControlId == controlId else {
                if code != "runner_unavailable" {
                    Self.recordExpiredControlId(controlId, in: &next)
                    Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                }
                return ReduceResult(state: next)
            }
            switch code {
            case "subagent_stale":
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                next.subagentStopPhases[itemId] = .notice("이미 종료되었거나 최신 상태가 바뀌어 멈출 수 없습니다.")
                return Self.scheduleSubagentResync(in: next)
            case "subagent_not_controllable":
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                next.subagentStopPhases[itemId] = .notice("이 하위 에이전트는 개별 멈춤을 지원하지 않습니다.")
                return ReduceResult(state: next)
            case "runner_unavailable":
                next.subagentStopPhases[itemId] = .notice("실행기 연결이 끊겨 멈춤을 보내지 못했습니다. 잠시 후 다시 시도해 주세요.")
                return ReduceResult(state: next)
            case "forbidden", "mobile_readonly", "unauthorized":
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripAndExpireSubagentControls(in: &next)
                next.subagentStopPhases[itemId] = .notice(message)
                return ReduceResult(state: next)
            case "subagent_not_found":
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                next.subagentStopPhases[itemId] = .notice("대상 하위 에이전트를 찾을 수 없습니다.")
                return Self.scheduleSubagentResync(in: next)
            case nil:
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                next.subagentStopPhases[itemId] = .unknown
                return Self.scheduleSubagentResync(in: next)
            default:
                Self.recordExpiredControlId(controlId, in: &next)
                Self.stripSubagentControl(in: &next, itemId: itemId, matchingControlId: controlId)
                next.subagentStopPhases[itemId] = .notice(message)
                return Self.scheduleSubagentResync(in: next)
            }

        case .toggleQuestionOption, .updateQuestionText, .answerQuestion, .dismissQuestion,
             .questionSettled, .questionFailed, .beginQuestionOutcomeCheck, .questionOutcomeChecked,
             .beginChoiceOutcomeCheck, .choiceOutcomeChecked, .resetCheckingQuestionOutcomes:
            return Self.reduceQuestion(intent, in: next)

        case .realtimeSubagentUpdated(let eventSessionId, let incoming):
            guard !next.sessionId.isEmpty, next.sessionId == eventSessionId else {
                return ReduceResult(state: next)
            }
            next.isRealtimeConnected = true
            let candidate = Self.applyControlEligibility(to: incoming, in: next)
            if let existingIndex = next.observedSubagents.firstIndex(where: { $0.id == candidate.id }) {
                next.observedSubagents[existingIndex] = candidate.mergingRealtimeUpdate(from: next.observedSubagents[existingIndex])
            } else {
                next.observedSubagents.append(candidate)
            }
            if candidate.status != .running {
                next.subagentStopPhases.removeValue(forKey: candidate.id)
            }
            next.observedSubagents = SessionObservedSubagent.sanitizedControls(
                next.observedSubagents,
                sessionId: next.sessionId
            )
            return ReduceResult(state: next)

        case .realtimeDeleted(let eventSessionId):
            guard next.sessionId.isEmpty || next.sessionId == eventSessionId else {
                return ReduceResult(state: next)
            }
            next.loadGeneration += 1
            next.isFetching = false
            next.isLoading = false
            next.isRealtimeConnected = true
            next.isDeleted = true
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.isInterrupting = false
            next.isAwaitingReply = false
            next.awaitingReplyBaselineCount = nil
            next.awaitingReplyIdlePolls = 0
            next.liveProgressLabel = nil
            next.turnStartedAt = nil
            next.activeTurnId = nil
            next.hasPendingResync = false
            next.followups = nil
            next.followupIndex = 0
            next.errorMessage = "다른 기기에서 이 대화가 삭제되었습니다."
            Self.stripAndExpireSubagentControls(in: &next)
            return ReduceResult(state: next)

        case .realtimeFailover(let eventSessionId, let event):
            guard event.isSessionScoped, event.targetId == eventSessionId,
                  next.sessionId == eventSessionId, !next.isDeleted,
                  !next.accessState.isUnavailable, next.session?.isArchived != true else {
                return ReduceResult(state: next)
            }
            next.isRealtimeConnected = true
            let anchorId = next.messages.last(where: { !($0.role == .user && $0.turnState == .queued) })?.id
            if let existing = next.failoverNotice {
                next.failoverNotice = existing.appending(event, anchorMessageId: anchorId)
            } else {
                next.failoverNotice = SessionFailoverNotice(
                    event: event,
                    anchorMessageId: anchorId
                )
            }
            let isFailureEvent = event.reason == "all_exhausted" || !event.hasDestination
            if isFailureEvent {
                next.failoverRetryPayload = nil
                let lastUser = next.messages.last(where: { $0.role == .user && $0.turnState.isSent })
                let submitted = next.lastSubmittedPayloadBySessionId[eventSessionId]
                if let lastUser {
                    let lastUserText = lastUser.restorableUnsentText ?? lastUser.content
                    let matchesSubmitted: Bool
                    if let submitted, submitted.hasContent {
                        if let submittedId = submitted.clientMessageId, let msgId = lastUser.clientMessageId {
                            matchesSubmitted = submittedId == msgId
                        } else if lastUser.clientMessageId == nil {
                            matchesSubmitted = submitted.text == lastUserText
                        } else {
                            matchesSubmitted = false
                        }
                    } else {
                        matchesSubmitted = false
                    }
                    if matchesSubmitted, let submitted {
                        next.failoverRetryPayload = submitted
                    } else if !lastUser.hasAttachments && lastUser.attachments.isEmpty {
                        let candidate = FailoverRetryPayload(
                            text: lastUserText,
                            clientMessageId: lastUser.clientMessageId
                        )
                        if candidate.hasContent {
                            next.failoverRetryPayload = candidate
                        }
                    }
                } else if let submitted, submitted.hasContent {
                    next.failoverRetryPayload = submitted
                }
            } else {
                next.failoverRetryPayload = nil
            }
            return ReduceResult(state: next)

        case .clearFailoverNotice:
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            return ReduceResult(state: next)

        case .retryFailoverMessage:
            guard !next.sessionId.isEmpty,
                  !next.isDeleted,
                  !next.accessState.isUnavailable,
                  next.session?.isArchived != true,
                  !next.isSendBusy,
                  !next.isTurnInFlight,
                  let payload = next.failoverRetryPayload,
                  payload.hasContent else {
                return ReduceResult(state: next)
            }
            next.activeRetryFailoverNotice = next.failoverNotice
            next.activeRetryFailoverPayload = payload
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.nextSendToken += 1
            let token = next.nextSendToken
            let retryModel = payload.model
            next.activeSendToken = token
            next.activeSendIsChoice = false
            next.activeSendDefaultReset = retryModel?.isDefaultReset == true
            next.activeSendPreservesDraft = true
            next.activeSendModel = retryModel
            next.isSending = true
            next.sendingAttachmentCount = payload.attachments.count
            next.materialSendRefusal = nil
            next.recallSendRefusal = nil
            next.errorMessage = nil
            next.followups = nil
            next.followupIndex = 0
            let clientMessageId = UUID().uuidString
            next.clientMessageIdsBySendToken[token] = clientMessageId
            next.lastSubmittedPayloadBySessionId[next.sessionId] = FailoverRetryPayload(
                text: payload.text,
                model: retryModel,
                attachments: payload.attachments,
                materialRef: payload.materialRef,
                quoteRefs: payload.quoteRefs,
                clientMessageId: clientMessageId
            )
            if !payload.quoteRefs.isEmpty {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithRecall(
                            sessionId: next.sessionId,
                            text: payload.text,
                            sendToken: token,
                            model: retryModel,
                            attachments: payload.attachments,
                            materialRef: payload.materialRef,
                            quoteRefs: payload.quoteRefs,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            if let materialRef = payload.materialRef {
                return ReduceResult(
                    state: next,
                    effects: [
                        .postMessageWithMaterial(
                            sessionId: next.sessionId,
                            text: payload.text,
                            sendToken: token,
                            model: retryModel,
                            attachments: payload.attachments,
                            materialRef: materialRef,
                            clientMessageId: clientMessageId
                        )
                    ]
                )
            }
            return ReduceResult(
                state: next,
                effects: [
                    .postMessage(
                        sessionId: next.sessionId,
                        text: payload.text,
                        sendToken: token,
                        model: retryModel,
                        attachments: payload.attachments,
                        clientMessageId: clientMessageId
                    )
                ]
            )

        case .realtimeSchedulesUpdated(let eventSessionId):
            guard !next.sessionId.isEmpty, next.sessionId == eventSessionId, !next.isDeleted else {
                return ReduceResult(state: next)
            }
            next.isRealtimeConnected = true
            next.realtimeOverviewRevision &+= 1
            return ReduceResult(state: next)

        case .realtimeAutonomyUpdated(let eventSessionId, let autonomy):
            guard next.sessionId == eventSessionId, !next.isDeleted else { return ReduceResult(state: next) }
            next.isRealtimeConnected = true
            next.realtimeOverviewRevision &+= 1
            next.session = next.session?.withAutonomy(autonomy)
            return ReduceResult(state: next)

        case .realtimePinnedUpdated(let eventSessionId, let pinnedAt):
            guard next.sessionId == eventSessionId, !next.isDeleted else { return ReduceResult(state: next) }
            next.isRealtimeConnected = true
            next.realtimeOverviewRevision &+= 1
            next.session = next.session?.withPinnedAt(pinnedAt)
            return ReduceResult(state: next)

        case .realtimeFollowupsUpdated(let eventSessionId, let followups):
            guard !next.sessionId.isEmpty, next.sessionId == eventSessionId, !next.isDeleted else {
                return ReduceResult(state: next)
            }
            next.isRealtimeConnected = true
            if let incomingTurnId = followups?.turnId?.trimmingCharacters(in: .whitespacesAndNewlines),
               !incomingTurnId.isEmpty,
               let latestTurnId = next.messages.last(where: { $0.turnState.isSent && $0.turnId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false })?.turnId?.trimmingCharacters(in: .whitespacesAndNewlines),
               incomingTurnId != latestTurnId {
                return ReduceResult(state: next)
            }
            if next.followups?.itemId != followups?.itemId {
                next.followupIndex = 0
            }
            next.followups = followups
            return ReduceResult(state: next)

        case .cycleFollowupSuggestion(let delta):
            guard let count = next.followups?.suggestions.count, count > 1 else {
                return ReduceResult(state: next)
            }
            next.followupIndex = ((next.followupIndex + delta) % count + count) % count
            return ReduceResult(state: next)

        case .dismissFollowupSuggestion:
            if let itemId = next.followups?.itemId {
                next.dismissedFollowupItemId = itemId
            }
            return ReduceResult(state: next)

        case .realtimeDisconnected(let eventSessionId):
            guard next.sessionId.isEmpty || next.sessionId == eventSessionId else {
                return ReduceResult(state: next)
            }
            next.isRealtimeConnected = false
            next.failoverNotice = nil
            next.failoverRetryPayload = nil
            next.activeRetryFailoverNotice = nil
            next.activeRetryFailoverPayload = nil
            next.followups = nil
            Self.stripAndExpireSubagentControls(in: &next)
            return ReduceResult(state: next)

        case .clearSubagentControls:
            Self.stripSubagentControlsOnly(in: &next)
            return ReduceResult(state: next, effects: [.clearRealtimeConnectionId])

        case .realtimeProgress(let turnId, let label):
            next.isRealtimeConnected = true
            if let turnId = turnId?.trimmingCharacters(in: .whitespacesAndNewlines),
               !turnId.isEmpty,
               next.livenessGuard.isTurnTerminal(turnId) {
                return ReduceResult(state: next)
            }
            if let label, !label.isEmpty {
                next.liveProgressLabel = label
                if next.turnStartedAt == nil {
                    next.turnStartedAt = Date()
                }
            }
            return ReduceResult(state: next)

        case .realtimeTerminal(let turnId):
            next.isRealtimeConnected = true
            next.realtimeOverviewRevision &+= 1
            if let turnId = turnId?.trimmingCharacters(in: .whitespacesAndNewlines), !turnId.isEmpty {
                next.livenessGuard.markTurnTerminal(turnId)
            }
            next.liveProgressLabel = nil
            next.isInterrupting = false
            next.isAwaitingReply = false
            next.awaitingReplyBaselineCount = nil
            next.awaitingReplyIdlePolls = 0
            next.turnStartedAt = nil
            next.activeTurnId = nil
            next.hasPendingResync = false
            guard !next.sessionId.isEmpty else { return ReduceResult(state: next) }
            next.loadGeneration += 1
            next.isFetching = true
            return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])

        case .resetForConnectionChange:
            return ReduceResult(state: state.afterConnectionChange(), effects: [.clearRealtimeConnectionId, .cancelPendingStopSubagents])

        case .loadEarlierTurns:
            guard !next.sessionId.isEmpty,
                  !next.isOffline,
                  !next.accessState.isUnavailable,
                  !next.earlierTurnsState.isLoading,
                  next.earlierTurnsState.hasMore,
                  let cursor = next.oldestTurnId ?? next.messages.first(where: { $0.turnId?.isEmpty == false })?.turnId,
                  !cursor.isEmpty,
                  next.inFlightEarlierTurnsCursor != cursor else {
                return ReduceResult(state: next)
            }
            next.inFlightEarlierTurnsCursor = cursor
            next.earlierTurnsState = .loading(cursor: cursor)
            return ReduceResult(state: next, effects: [.fetchEarlierTurns(sessionId: next.sessionId, beforeTurnId: cursor)])

        case .earlierTurnsLoaded(let sid, let cursor, let olderMessages, let hasMoreTurns, let earlierTurns, let nextOldestTurnId):
            guard sid == next.sessionId, next.inFlightEarlierTurnsCursor == cursor else {
                return ReduceResult(state: next)
            }
            next.inFlightEarlierTurnsCursor = nil
            let existingIds = Set(next.messages.map(\.id))
            let prepended = olderMessages.filter { !existingIds.contains($0.id) }
            if !prepended.isEmpty {
                next.messages = prepended + next.messages
            }
            next.oldestTurnId = nextOldestTurnId ?? prepended.first(where: { $0.turnId?.isEmpty == false })?.turnId ?? next.oldestTurnId
            next.earlierTurnsState = hasMoreTurns
                ? .loaded(hasMore: true, earlierCount: earlierTurns)
                : .end
            return ReduceResult(state: next)

        case .earlierTurnsFailed(let sid, let cursor, let message):
            guard sid == next.sessionId, next.inFlightEarlierTurnsCursor == cursor else {
                return ReduceResult(state: next)
            }
            next.inFlightEarlierTurnsCursor = nil
            next.earlierTurnsState = .failed(message: message)
            return ReduceResult(state: next)
        }
    }

    private static func resolveDraftClientMessageId(
        in state: inout ProjectSessionState,
        sessionId: String,
        fingerprint: SessionSendFingerprint
    ) -> String {
        if let pending = state.pendingClientMessageIdsBySessionId[sessionId],
           pending.fingerprint == fingerprint {
            return pending.clientMessageId
        }
        let created = UUID().uuidString
        state.pendingClientMessageIdsBySessionId[sessionId] = PendingSessionClientMessageId(
            fingerprint: fingerprint,
            clientMessageId: created
        )
        return created
    }

    private static func reduceSubmitChoice(
        _ text: String,
        card: (messageId: String, blockId: String)?,
        in state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !next.sessionId.isEmpty,
              !next.accessState.isUnavailable,
              !trimmed.isEmpty,
              !next.isSendBusy,
              !next.isTurnInFlight,
              !next.isDeleted,
              next.session?.isArchived != true else {
            return ReduceResult(state: next)
        }
        let sessionOutcomes = next.choiceOutcomesBySessionId[next.sessionId] ?? [:]
        if let card {
            if next.submittedChoiceMessageIdsBySessionId[next.sessionId]?.contains(card.messageId) == true {
                return ReduceResult(state: next)
            }
            if next.pendingChoiceBySendToken.values.contains(where: { $0.sessionId == next.sessionId && $0.messageId == card.messageId }) {
                return ReduceResult(state: next)
            }
            if sessionOutcomes.values.contains(where: { $0.messageId == card.messageId && $0.isUncertain }) {
                return ReduceResult(state: next)
            }
        } else {
            if next.pendingChoiceBySendToken.values.contains(where: { $0.sessionId == next.sessionId }) {
                return ReduceResult(state: next)
            }
            if sessionOutcomes.values.contains(where: \.isUncertain) {
                return ReduceResult(state: next)
            }
        }
        next.nextSendToken += 1
        let token = next.nextSendToken
        let choiceKey = SessionChoiceClientMessageKey(
            sessionId: next.sessionId,
            anchorMessageId: next.lastSentMessage?.id,
            text: trimmed
        )
        let clientMessageId = Self.resolveChoiceClientMessageId(in: &next, key: choiceKey)
        next.clientMessageIdsBySendToken[token] = clientMessageId
        if let card {
            let storageKey = SessionChoiceOutcome.storageKey(messageId: card.messageId, blockId: card.blockId)
            next.choiceOutcomesBySessionId[next.sessionId]?.removeValue(forKey: storageKey)
            if next.choiceOutcomesBySessionId[next.sessionId]?.isEmpty == true {
                next.choiceOutcomesBySessionId.removeValue(forKey: next.sessionId)
            }
            next.pendingChoiceBySendToken[token] = SessionPendingChoiceContext(
                sessionId: next.sessionId,
                messageId: card.messageId,
                blockId: card.blockId,
                submittedText: trimmed,
                clientMessageId: clientMessageId
            )
        }
        next.failoverNotice = nil
        next.failoverRetryPayload = nil
        next.activeRetryFailoverNotice = nil
        next.activeRetryFailoverPayload = nil
        next.lastSubmittedPayloadBySessionId[next.sessionId] = FailoverRetryPayload(
            text: trimmed,
            model: next.selectedModel,
            clientMessageId: clientMessageId
        )
        next.activeSendToken = token
        next.activeSendIsChoice = true
        next.activeSendPreservesDraft = false
        next.lastChoiceSendFailure = nil
        next.activeSendDefaultReset = next.selectedModel?.isDefaultReset == true
        next.activeSendModel = next.selectedModel
        next.isSending = true
        next.sendingAttachmentCount = 0
        next.errorMessage = nil
        return ReduceResult(
            state: next,
            effects: [
                .postMessage(
                    sessionId: next.sessionId,
                    text: trimmed,
                    sendToken: token,
                    model: next.selectedModel,
                    attachments: [],
                    clientMessageId: clientMessageId
                )
            ]
        )
    }

    private static func resolveChoiceClientMessageId(
        in state: inout ProjectSessionState,
        key: SessionChoiceClientMessageKey
    ) -> String {
        if let existing = state.choiceClientMessageIds[key] {
            return existing
        }
        let created = UUID().uuidString
        state.choiceClientMessageIds[key] = created
        return created
    }

    private static func forgetClientMessageId(_ clientMessageId: String, in state: inout ProjectSessionState) {
        state.pendingClientMessageIdsBySessionId = state.pendingClientMessageIdsBySessionId.filter {
            $0.value.clientMessageId != clientMessageId
        }
        state.choiceClientMessageIds = state.choiceClientMessageIds.filter {
            $0.value != clientMessageId
        }
    }

    @discardableResult
    private static func reduceCompact(
        _ command: SessionCompactCommand,
        text: String,
        state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        if !next.attachments.isEmpty || next.attachedMaterial != nil || !next.attachedQuotes.isEmpty {
            next.errorMessage = "/compact에는 첨부·자료·인용을 함께 보낼 수 없습니다."
        } else if next.isTurnInFlight {
            next.errorMessage = "답변이 진행 중일 때는 문맥 압축을 실행할 수 없습니다."
        } else if case .busy = next.compactionStatusBySessionId[next.sessionId]?.phase {
            next.errorMessage = "이미 대화 문맥 압축을 요청하고 있습니다."
        } else if command.exceedsFocusLimit {
            next.errorMessage = "/compact 뒤에 적는 내용은 \(SessionCompactCommand.maxFocusBytes)바이트까지 쓸 수 있습니다."
        } else {
            return startCompaction(focus: command.focus, pendingText: text, state: next)
        }
        return ReduceResult(state: next)
    }

    private static func startCompaction(
        focus: String?,
        pendingText: String?,
        state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        next.nextSendToken += 1
        let token = next.nextSendToken
        next.activeSendToken = token
        next.activeSendIsChoice = false
        next.activeSendDefaultReset = false
        next.activeSendModel = nil
        next.isSending = true
        next.sendingAttachmentCount = 0
        next.errorMessage = nil
        next.compactedSessionId = nil
        if let pendingText {
            next.pendingSubmissionsBySessionId[next.sessionId, default: []].append(
                PendingComposerSubmission(
                    sendToken: token,
                    text: pendingText,
                    attachmentIds: [],
                    materialRef: nil,
                    sentDefaultReset: false,
                    sentModel: nil
                )
            )
        }
        let anchor = Self.currentCompactionAnchor(in: next, sessionId: next.sessionId)
        next.compactionStatusBySessionId[next.sessionId] = SessionCompactionStatus(
            phase: .busy(sendToken: token),
            focus: focus,
            anchorMessageId: anchor.messageId,
            anchorCaptured: anchor.captured
        )
        return ReduceResult(
            state: next,
            effects: [.compactSession(sessionId: next.sessionId, focus: focus, sendToken: token)]
        )
    }

    private static func currentCompactionAnchor(
        in state: ProjectSessionState,
        sessionId: String
    ) -> (messageId: String?, captured: Bool) {
        guard state.sessionId == sessionId else {
            return (nil, false)
        }
        if state.messages.isEmpty && (state.isLoading || state.isFetching) {
            return (nil, false)
        }
        return (state.messages.last { $0.turnState.isSent }?.id, true)
    }

    private static func reconcileSubmittedSessionDraft(
        in state: inout ProjectSessionState,
        sessionId: String,
        sendToken: Int
    ) -> PendingComposerSubmission? {
        guard let pending = clearPendingSessionSubmission(
            in: &state,
            sessionId: sessionId,
            sendToken: sendToken
        ) else {
            return nil
        }
        removeSentContent(pending, in: &state, sessionId: sessionId)
        return pending
    }

    private static func removeSentContent(
        _ pending: PendingComposerSubmission,
        in state: inout ProjectSessionState,
        sessionId: String
    ) {
        if state.sessionId == sessionId {
            let reconciled = pending.reconciling(
                ComposerDraftSnapshot(
                    text: state.composerText,
                    attachments: state.attachments,
                    attachedMaterial: state.attachedMaterial
                )
            )
            state.composerText = reconciled.text
            state.attachments = reconciled.attachments
            state.attachedMaterial = reconciled.attachedMaterial
            if reconciled.attachedMaterial == nil {
                state.materialSendRefusal = nil
            }
            if reconciled.hasDraftState {
                state.draftsBySessionId[sessionId] = reconciled
            } else {
                state.draftsBySessionId.removeValue(forKey: sessionId)
            }
        } else if let cached = state.draftsBySessionId[sessionId] {
            let reconciled = pending.reconciling(cached)
            if reconciled.hasDraftState {
                state.draftsBySessionId[sessionId] = reconciled
            } else {
                state.draftsBySessionId.removeValue(forKey: sessionId)
            }
        }
    }

    @discardableResult
    private static func clearPendingSessionSubmission(
        in state: inout ProjectSessionState,
        sessionId: String,
        sendToken: Int
    ) -> PendingComposerSubmission? {
        guard var list = state.pendingSubmissionsBySessionId[sessionId],
              let idx = list.firstIndex(where: { $0.sendToken == sendToken }) else {
            return nil
        }
        let removed = list.remove(at: idx)
        if list.isEmpty {
            state.pendingSubmissionsBySessionId.removeValue(forKey: sessionId)
        } else {
            state.pendingSubmissionsBySessionId[sessionId] = list
        }
        return removed
    }

    private static let maxExpiredSubagentControlIds = 256

    private static func recordExpiredControlId(_ controlId: String, in state: inout ProjectSessionState) {
        if state.expiredSubagentControlIds.count >= maxExpiredSubagentControlIds {
            state.expiredSubagentControlIds.removeAll(keepingCapacity: true)
        }
        state.expiredSubagentControlIds.insert(controlId)
    }

    private static func stripSubagentControlsOnly(in state: inout ProjectSessionState) {
        state.observedSubagents = state.observedSubagents.map { $0.strippingControl() }
    }

    private static func stripAndExpireSubagentControls(in state: inout ProjectSessionState) {
        for child in state.observedSubagents {
            if let controlId = child.effectiveControlId {
                recordExpiredControlId(controlId, in: &state)
            }
        }
        state.observedSubagents = state.observedSubagents.map { $0.strippingControl() }
    }

    private static func stripSubagentControl(
        in state: inout ProjectSessionState,
        itemId: String,
        matchingControlId: String
    ) {
        guard let index = state.observedSubagents.firstIndex(where: { $0.id == itemId }) else { return }
        guard state.observedSubagents[index].effectiveControlId == matchingControlId else { return }
        recordExpiredControlId(matchingControlId, in: &state)
        state.observedSubagents[index] = state.observedSubagents[index].strippingControl()
    }

    private static func applyControlEligibility(
        to child: SessionObservedSubagent,
        in state: ProjectSessionState
    ) -> SessionObservedSubagent {
        guard let controlId = child.effectiveControlId,
              !state.expiredSubagentControlIds.contains(controlId),
              controlId != state.sessionId.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return child.strippingControl()
        }
        switch state.subagentStopPhases[child.id] {
        case .stopping, .requested, .unknown:
            return child.strippingControl()
        case .notice, .none:
            return child
        }
    }

    private static func reconcileObservedSubagents(
        in state: inout ProjectSessionState,
        incoming: [SessionObservedSubagent],
        sessionId: String
    ) {
        let incomingById = Dictionary(incoming.map { ($0.id, $0) }, uniquingKeysWith: { _, latest in latest })
        for (itemId, _) in state.subagentStopPhases {
            guard let updated = incomingById[itemId], updated.status == .running else {
                state.subagentStopPhases.removeValue(forKey: itemId)
                continue
            }
        }
        let sanitized = SessionObservedSubagent.sanitizedControls(incoming, sessionId: sessionId)
        state.observedSubagents = sanitized.map { applyControlEligibility(to: $0, in: state) }
    }

    static func scheduleSubagentResync(
        in state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        guard !next.sessionId.isEmpty else { return ReduceResult(state: next) }
        if next.isFetching {
            next.hasPendingResync = true
            return ReduceResult(state: next)
        }
        next.hasPendingResync = false
        next.loadGeneration += 1
        next.isFetching = true
        return ReduceResult(state: next, effects: [.fetchSession(sessionId: next.sessionId, generation: next.loadGeneration)])
    }
}
