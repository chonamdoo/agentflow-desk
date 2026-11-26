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
    public var refusals: [String: ApprovalRefusal]
    public var refusalBanner: String?
    public var errorMessage: String?

    public init(
        approvals: [ApprovalRequest] = [],
        selectedApprovalId: String? = nil,
        isLoading: Bool = false,
        pendingSubmissionIds: Set<String> = [],
        acceptedMessages: [String: String] = [:],
        refusals: [String: ApprovalRefusal] = [:],
        refusalBanner: String? = nil,
        errorMessage: String? = nil
    ) {
        self.approvals = approvals
        self.selectedApprovalId = selectedApprovalId
        self.isLoading = isLoading
        self.pendingSubmissionIds = pendingSubmissionIds
        self.acceptedMessages = acceptedMessages
        self.refusals = refusals
        self.refusalBanner = refusalBanner
        self.errorMessage = errorMessage
    }
}

public enum InboxIntent: Sendable, Equatable {
    case load
    case loaded([ApprovalRequest])
    case loadFailed(String)
    case select(String?)
    case decide(approvalId: String, decision: ApprovalResolution, reason: String? = nil)
    case decisionSubmitted(ApprovalOutcome)
    case decisionFailed(approvalId: String, message: String)
    case dismissNotice
}

public enum InboxEffect: Sendable, Equatable {
    case fetchApprovals
    case executeDecision(approval: ApprovalRequest, decision: ApprovalResolution, reason: String? = nil)
}

public struct InboxReducer: MviReducer {
    public init() {}

    public func reduce(state: InboxState, intent: InboxIntent) -> ReduceResult<InboxState, InboxEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchApprovals])

        case .loaded(let items):
            next.isLoading = false
            next.approvals = ApprovalRequest.sortNarrowFirst(items)
            let liveIds = Set(next.approvals.map(\.id))
            next.acceptedMessages = next.acceptedMessages.filter { liveIds.contains($0.key) }
            next.refusals = next.refusals.filter { liveIds.contains($0.key) }
            if let selected = next.selectedApprovalId,
               !next.approvals.contains(where: { $0.id == selected }) {
                next.selectedApprovalId = next.approvals.first?.id
            }
            return ReduceResult(state: next)

        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .select(let id):
            next.selectedApprovalId = id
            return ReduceResult(state: next)

        case .decide(let approvalId, let decision, let reason):
            guard let approval = next.approvals.first(where: { $0.id == approvalId }) else {
                return ReduceResult(state: next)
            }
            guard !next.pendingSubmissionIds.contains(approvalId) else {
                return ReduceResult(state: next)
            }
            next.pendingSubmissionIds.insert(approvalId)
            next.refusalBanner = nil
            next.refusals[approvalId] = nil
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.executeDecision(approval: approval, decision: decision, reason: reason)]
            )

        case .decisionSubmitted(let outcome):
            next.pendingSubmissionIds.remove(outcome.approvalId)
            if let refusalCode = outcome.refusalCode {
                next.refusalBanner = "[\(refusalCode)] \(outcome.message)"
                next.refusals[outcome.approvalId] = ApprovalRefusal(code: refusalCode, message: outcome.message)
                return ReduceResult(state: next)
            }
            next.refusals[outcome.approvalId] = nil
            next.acceptedMessages[outcome.approvalId] = outcome.message
            return ReduceResult(state: next, effects: [.fetchApprovals])

        case .decisionFailed(let approvalId, let message):
            next.pendingSubmissionIds.remove(approvalId)
            next.errorMessage = message
            return ReduceResult(state: next)

        case .dismissNotice:
            next.refusalBanner = nil
            next.errorMessage = nil
            return ReduceResult(state: next)
        }
    }
}

public struct BotsState: Sendable, Equatable {
    public var bots: [BotSummary]
    public var rooms: [RoomSummary]
    public var selectedBotId: String?
    public var deliverables: [DeliverableReceipt]
    public var diffFiles: [DiffFile]
    /// Runs the server accepted for a prompt, by bot; the transcript only changes via the stream.
    public var queuedRunIds: [String: String]
    /// Form submissions (keyed by GenUI block id) the server accepted, with the approval id it created.
    public var acceptedSubmissions: [String: String]
    /// Form submissions the server refused or that failed in transit, with the reason.
    public var failedSubmissions: [String: String]
    public var pendingSubmissions: Set<String>
    /// Last composer prompt failure, by bot.
    public var promptErrors: [String: String]
    /// Rooms / deliverables / run-diff reads that failed; shown, never swallowed.
    public var detailError: String?
    public var mcpInstalls: [McpInstallSummary]
    public var mcpBusyInstallIds: Set<String>
    public var mcpError: String?
    public var isLoading: Bool
    public var errorMessage: String?

    public init(
        bots: [BotSummary] = [],
        rooms: [RoomSummary] = [],
        selectedBotId: String? = nil,
        deliverables: [DeliverableReceipt] = [],
        diffFiles: [DiffFile] = [],
        queuedRunIds: [String: String] = [:],
        acceptedSubmissions: [String: String] = [:],
        failedSubmissions: [String: String] = [:],
        pendingSubmissions: Set<String> = [],
        promptErrors: [String: String] = [:],
        detailError: String? = nil,
        mcpInstalls: [McpInstallSummary] = [],
        mcpBusyInstallIds: Set<String> = [],
        mcpError: String? = nil,
        isLoading: Bool = false,
        errorMessage: String? = nil
    ) {
        self.bots = bots
        self.rooms = rooms
        self.selectedBotId = selectedBotId
        self.deliverables = deliverables
        self.diffFiles = diffFiles
        self.queuedRunIds = queuedRunIds
        self.acceptedSubmissions = acceptedSubmissions
        self.failedSubmissions = failedSubmissions
        self.pendingSubmissions = pendingSubmissions
        self.promptErrors = promptErrors
        self.detailError = detailError
        self.mcpInstalls = mcpInstalls
        self.mcpBusyInstallIds = mcpBusyInstallIds
        self.mcpError = mcpError
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }
}

public enum BotsIntent: Sendable, Equatable {
    case load
    case loaded([BotSummary])
    case loadFailed(String)
    case selectBot(String)
    case deliverablesLoaded([DeliverableReceipt])
    case diffLoaded([DiffFile])
    case sendPrompt(botId: String, prompt: String)
    case promptQueued(botId: String, runId: String)
    case promptFailed(botId: String, message: String)
    case submitGenUi(botId: String, blockId: String, values: [String: String])
    case genUiSubmitted(GenUiSubmission)
    case genUiFailed(blockId: String, message: String)
    case roomsLoaded([RoomSummary])
    case detailFailed(String)
    case loadMcpInstalls
    case mcpInstallsLoaded([McpInstallSummary])
    case toggleMcpForBot(installId: String, botId: String, enabled: Bool)
    case mcpToggled(McpInstallSummary)
    case mcpFailed(String)
}

public enum BotsEffect: Sendable, Equatable {
    case fetchBots
    case fetchRooms
    case fetchDeliverables(botId: String)
    case fetchRunDiff(runId: String)
    case dispatchPrompt(botId: String, prompt: String)
    case submitGenUi(botId: String, blockId: String, values: [String: String])
    case fetchMcpInstalls
    case patchMcpInstall(installId: String, botId: String, enabled: Bool)
}

public struct BotsReducer: MviReducer {
    public init() {}

    public func reduce(state: BotsState, intent: BotsIntent) -> ReduceResult<BotsState, BotsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            next.detailError = nil
            return ReduceResult(state: next, effects: [.fetchBots, .fetchRooms, .fetchMcpInstalls])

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
            var effects: [BotsEffect] = [.fetchDeliverables(botId: botId)]
            if let runId = next.bots.first(where: { $0.id == botId })?.activeRunId {
                effects.append(.fetchRunDiff(runId: runId))
            }
            return ReduceResult(state: next, effects: effects)

        case .deliverablesLoaded(let receipts):
            next.deliverables = receipts
            return ReduceResult(state: next)

        case .diffLoaded(let files):
            next.diffFiles = files
            return ReduceResult(state: next)

        case .sendPrompt(let botId, let prompt):
            let cleaned = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !cleaned.isEmpty else { return ReduceResult(state: next) }
            next.promptErrors[botId] = nil
            return ReduceResult(state: next, effects: [.dispatchPrompt(botId: botId, prompt: cleaned)])

        case .promptQueued(let botId, let runId):
            next.queuedRunIds[botId] = runId
            return ReduceResult(state: next, effects: [.fetchBots])

        case .promptFailed(let botId, let message):
            next.promptErrors[botId] = message
            return ReduceResult(state: next)

        case .submitGenUi(let botId, let blockId, let values):
            guard !next.pendingSubmissions.contains(blockId), next.acceptedSubmissions[blockId] == nil else {
                return ReduceResult(state: next)
            }
            next.pendingSubmissions.insert(blockId)
            next.failedSubmissions[blockId] = nil
            return ReduceResult(state: next, effects: [.submitGenUi(botId: botId, blockId: blockId, values: values)])

        case .genUiSubmitted(let submission):
            next.pendingSubmissions.remove(submission.blockId)
            next.acceptedSubmissions[submission.blockId] = submission.approvalId
            return ReduceResult(state: next, effects: [.fetchBots])

        case .genUiFailed(let blockId, let message):
            next.pendingSubmissions.remove(blockId)
            next.failedSubmissions[blockId] = message
            return ReduceResult(state: next)

        case .detailFailed(let message):
            next.detailError = message
            return ReduceResult(state: next)

        case .roomsLoaded(let rooms):
            next.rooms = rooms
            return ReduceResult(state: next)

        case .loadMcpInstalls:
            next.mcpError = nil
            return ReduceResult(state: next, effects: [.fetchMcpInstalls])

        case .mcpInstallsLoaded(let installs):
            next.mcpInstalls = installs
            next.mcpError = nil
            return ReduceResult(state: next)

        case .toggleMcpForBot(let installId, let botId, let enabled):
            next.mcpBusyInstallIds.insert(installId)
            next.mcpError = nil
            return ReduceResult(state: next, effects: [.patchMcpInstall(installId: installId, botId: botId, enabled: enabled)])

        case .mcpToggled(let updated):
            next.mcpBusyInstallIds.remove(updated.installId)
            if let idx = next.mcpInstalls.firstIndex(where: { $0.installId == updated.installId }) {
                next.mcpInstalls[idx] = updated
            } else {
                next.mcpInstalls.append(updated)
            }
            return ReduceResult(state: next)

        case .mcpFailed(let message):
            next.mcpBusyInstallIds.removeAll()
            next.mcpError = message
            return ReduceResult(state: next)
        }
    }
}

public struct OrchestratorState: Sendable, Equatable {
    public var messages: [OrchestratorMessage]
    public var composerText: String
    public var isSending: Bool
    public var errorMessage: String?

    public init(
        messages: [OrchestratorMessage] = [],
        composerText: String = "",
        isSending: Bool = false,
        errorMessage: String? = nil
    ) {
        self.messages = messages
        self.composerText = composerText
        self.isSending = isSending
        self.errorMessage = errorMessage
    }
}

public enum OrchestratorIntent: Sendable, Equatable {
    case updateComposer(String)
    case submitPrompt
    case responseReceived(OrchestratorMessage)
    case sendFailed(String)
}

public enum OrchestratorEffect: Sendable, Equatable {
    case sendPrompt(String)
}

public struct OrchestratorReducer: MviReducer {
    public init() {}

    public func reduce(
        state: OrchestratorState,
        intent: OrchestratorIntent
    ) -> ReduceResult<OrchestratorState, OrchestratorEffect> {
        var next = state
        switch intent {
        case .updateComposer(let value):
            next.composerText = value
            return ReduceResult(state: next)

        case .submitPrompt:
            let trimmed = next.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty, !next.isSending else { return ReduceResult(state: next) }
            next.messages.append(
                OrchestratorMessage(
                    id: UUID().uuidString,
                    role: .user,
                    text: trimmed,
                    timestamp: Date()
                )
            )
            next.composerText = ""
            next.isSending = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.sendPrompt(trimmed)])

        case .responseReceived(let message):
            next.isSending = false
            next.messages.append(message)
            return ReduceResult(state: next)

        case .sendFailed(let message):
            next.isSending = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}

public struct ProjectsState: Sendable, Equatable {
    public var projects: [ProjectSummary]
    public var selectedProjectId: String?
    public var issues: [IssueSummary]
    public var isLoading: Bool
    public var errorMessage: String?

    public init(
        projects: [ProjectSummary] = [],
        selectedProjectId: String? = nil,
        issues: [IssueSummary] = [],
        isLoading: Bool = false,
        errorMessage: String? = nil
    ) {
        self.projects = projects
        self.selectedProjectId = selectedProjectId
        self.issues = issues
        self.isLoading = isLoading
        self.errorMessage = errorMessage
    }
}

public enum ProjectsIntent: Sendable, Equatable {
    case load
    case loaded([ProjectSummary])
    case selectProject(String)
    case issuesLoaded([IssueSummary])
    case loadFailed(String)
}

public enum ProjectsEffect: Sendable, Equatable {
    case fetchProjects
    case fetchIssues(projectId: String)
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
            next.isLoading = false
            next.projects = projects
            if next.selectedProjectId == nil, let first = projects.first {
                next.selectedProjectId = first.id
                return ReduceResult(state: next, effects: [.fetchIssues(projectId: first.id)])
            }
            return ReduceResult(state: next)

        case .selectProject(let id):
            next.selectedProjectId = id
            return ReduceResult(state: next, effects: [.fetchIssues(projectId: id)])

        case .issuesLoaded(let issues):
            next.issues = issues
            return ReduceResult(state: next)

        case .loadFailed(let message):
            next.isLoading = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}
