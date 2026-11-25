import Foundation

public struct InboxState: Sendable, Equatable {
    public var approvals: [ApprovalRequest]
    public var selectedApprovalId: String?
    public var isLoading: Bool
    public var pendingSubmissionIds: Set<String>
    public var refusalBanner: String?
    public var errorMessage: String?

    public init(
        approvals: [ApprovalRequest] = [],
        selectedApprovalId: String? = nil,
        isLoading: Bool = false,
        pendingSubmissionIds: Set<String> = [],
        refusalBanner: String? = nil,
        errorMessage: String? = nil
    ) {
        self.approvals = approvals
        self.selectedApprovalId = selectedApprovalId
        self.isLoading = isLoading
        self.pendingSubmissionIds = pendingSubmissionIds
        self.refusalBanner = refusalBanner
        self.errorMessage = errorMessage
    }
}

public enum InboxIntent: Sendable, Equatable {
    case load
    case loaded([ApprovalRequest])
    case loadFailed(String)
    case select(String?)
    case decide(approvalId: String, decision: ApprovalResolution)
    case decisionSubmitted(ApprovalOutcome)
    case decisionFailed(approvalId: String, message: String)
    case dismissNotice
}

public enum InboxEffect: Sendable, Equatable {
    case fetchApprovals
    case executeDecision(approval: ApprovalRequest, decision: ApprovalResolution)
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

        case .decide(let approvalId, let decision):
            guard let approval = next.approvals.first(where: { $0.id == approvalId }) else {
                return ReduceResult(state: next)
            }
            guard !next.pendingSubmissionIds.contains(approvalId) else {
                return ReduceResult(state: next)
            }
            next.pendingSubmissionIds.insert(approvalId)
            next.refusalBanner = nil
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.executeDecision(approval: approval, decision: decision)]
            )

        case .decisionSubmitted(let outcome):
            next.pendingSubmissionIds.remove(outcome.approvalId)
            if let refusalCode = outcome.refusalCode {
                next.refusalBanner = "[\(refusalCode)] \(outcome.message)"
                return ReduceResult(state: next)
            }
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
    public var selectedBotId: String?
    public var deliverables: [DeliverableReceipt]
    public var diffFiles: [DiffFile]
    public var isLoading: Bool
    public var errorMessage: String?

    public init(
        bots: [BotSummary] = [],
        selectedBotId: String? = nil,
        deliverables: [DeliverableReceipt] = [],
        diffFiles: [DiffFile] = [],
        isLoading: Bool = false,
        errorMessage: String? = nil
    ) {
        self.bots = bots
        self.selectedBotId = selectedBotId
        self.deliverables = deliverables
        self.diffFiles = diffFiles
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
}

public enum BotsEffect: Sendable, Equatable {
    case fetchBots
    case fetchDeliverables(botId: String)
    case fetchRunDiff(runId: String)
    case dispatchPrompt(botId: String, prompt: String)
}

public struct BotsReducer: MviReducer {
    public init() {}

    public func reduce(state: BotsState, intent: BotsIntent) -> ReduceResult<BotsState, BotsEffect> {
        var next = state
        switch intent {
        case .load:
            next.isLoading = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.fetchBots])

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
            return ReduceResult(state: next, effects: [.dispatchPrompt(botId: botId, prompt: cleaned)])

        case .promptQueued:
            return ReduceResult(state: next, effects: [.fetchBots])
        }
    }
}

public struct ConnectionState: Sendable, Equatable {
    public var profiles: [RemoteHostProfile]
    public var activeProfileId: String?
    public var vpnStatus: VpnInterfaceStatus
    public var health: ServerHealth?
    public var isCheckingHealth: Bool
    public var isPairing: Bool
    public var pairingInput: String
    public var pendingConfirmation: PendingPairingConfirmation?
    public var errorMessage: String?

    public init(
        profiles: [RemoteHostProfile] = [],
        activeProfileId: String? = nil,
        vpnStatus: VpnInterfaceStatus = VpnInterfaceStatus(
            isConnected: false,
            hasUtunInterface: false,
            tailscaleIPv4: nil,
            interfaceNames: []
        ),
        health: ServerHealth? = nil,
        isCheckingHealth: Bool = false,
        isPairing: Bool = false,
        pairingInput: String = "",
        pendingConfirmation: PendingPairingConfirmation? = nil,
        errorMessage: String? = nil
    ) {
        self.profiles = profiles
        self.activeProfileId = activeProfileId
        self.vpnStatus = vpnStatus
        self.health = health
        self.isCheckingHealth = isCheckingHealth
        self.isPairing = isPairing
        self.pairingInput = pairingInput
        self.pendingConfirmation = pendingConfirmation
        self.errorMessage = errorMessage
    }

    public var activeProfile: RemoteHostProfile? {
        guard let activeProfileId else { return profiles.first }
        return profiles.first(where: { $0.id == activeProfileId })
    }
}

public enum ConnectionIntent: Sendable, Equatable {
    case load
    case loaded(profiles: [RemoteHostProfile], activeId: String?, vpn: VpnInterfaceStatus)
    case updatePairingInput(String)
    case receiveDeepLinkURI(String)
    case submitPairingURI(String)
    case confirmPendingPairing
    case cancelPendingPairing
    case pairingSucceeded(RemoteHostProfile)
    case pairingFailed(String)
    case selectProfile(String)
    case deleteProfile(String)
    case checkHealth
    case healthChecked(ServerHealth)
    case healthFailed(String)
    case vpnUpdated(VpnInterfaceStatus)
}

public enum ConnectionEffect: Sendable, Equatable {
    case loadConnectionState
    case pairURI(String)
    case activateProfile(String)
    case removeProfile(String)
    case probeHealth(RemoteHostProfile)
}

public struct ConnectionReducer: MviReducer {
    public init() {}

    public func reduce(
        state: ConnectionState,
        intent: ConnectionIntent
    ) -> ReduceResult<ConnectionState, ConnectionEffect> {
        var next = state
        switch intent {
        case .load:
            return ReduceResult(state: next, effects: [.loadConnectionState])

        case .loaded(let profiles, let activeId, let vpn):
            next.profiles = profiles
            next.activeProfileId = activeId
            next.vpnStatus = vpn
            if let active = next.activeProfile {
                next.isCheckingHealth = true
                return ReduceResult(state: next, effects: [.probeHealth(active)])
            }
            return ReduceResult(state: next)

        case .updatePairingInput(let value):
            next.pairingInput = value
            return ReduceResult(state: next)

        case .receiveDeepLinkURI(let rawURI):
            let trimmed = rawURI.trimmingCharacters(in: .whitespacesAndNewlines)
            next.pairingInput = trimmed
            next.errorMessage = nil
            guard !trimmed.isEmpty else {
                next.pendingConfirmation = nil
                return ReduceResult(state: next)
            }
            do {
                let payload = try PairingUriParser.parse(trimmed)
                let existing = matchingProfile(for: payload, in: next.profiles)
                next.pendingConfirmation = PendingPairingConfirmation(
                    rawURI: trimmed,
                    payload: payload,
                    existingProfile: existing
                )
            } catch {
                next.pendingConfirmation = nil
                next.errorMessage = error.localizedDescription
            }
            return ReduceResult(state: next)

        case .submitPairingURI(let uri):
            let trimmed = uri.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !trimmed.isEmpty else {
                next.errorMessage = "Enter an agentflow://pair URI."
                return ReduceResult(state: next)
            }
            do {
                let payload = try PairingUriParser.parse(trimmed)
                if let existing = matchingProfile(for: payload, in: next.profiles) {
                    next.errorMessage = nil
                    next.pendingConfirmation = PendingPairingConfirmation(
                        rawURI: trimmed,
                        payload: payload,
                        existingProfile: existing
                    )
                    return ReduceResult(state: next)
                }
            } catch {
                next.errorMessage = error.localizedDescription
                return ReduceResult(state: next)
            }
            next.isPairing = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.pairURI(trimmed)])

        case .confirmPendingPairing:
            guard let pending = next.pendingConfirmation else {
                return ReduceResult(state: next)
            }
            next.pendingConfirmation = nil
            next.isPairing = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.pairURI(pending.rawURI)])

        case .cancelPendingPairing:
            next.pendingConfirmation = nil
            return ReduceResult(state: next)

        case .pairingSucceeded(let profile):
            next.isPairing = false
            next.pairingInput = ""
            next.pendingConfirmation = nil
            if let index = next.profiles.firstIndex(where: { $0.id == profile.id }) {
                next.profiles[index] = profile
            } else {
                next.profiles.insert(profile, at: 0)
            }
            next.activeProfileId = profile.id
            next.isCheckingHealth = true
            return ReduceResult(state: next, effects: [.probeHealth(profile)])

        case .pairingFailed(let message):
            next.isPairing = false
            next.errorMessage = message
            return ReduceResult(state: next)

        case .selectProfile(let id):
            next.activeProfileId = id
            next.health = nil
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.activateProfile(id)])

        case .deleteProfile(let id):
            next.profiles.removeAll { $0.id == id }
            if next.activeProfileId == id {
                next.activeProfileId = next.profiles.first?.id
                next.health = nil
            }
            return ReduceResult(state: next, effects: [.removeProfile(id)])

        case .checkHealth:
            guard let active = next.activeProfile else {
                next.errorMessage = "No remote host configured."
                return ReduceResult(state: next)
            }
            next.isCheckingHealth = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.probeHealth(active)])

        case .healthChecked(let health):
            next.isCheckingHealth = false
            next.health = health
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .healthFailed(let message):
            next.isCheckingHealth = false
            next.health = nil
            next.errorMessage = message
            return ReduceResult(state: next)

        case .vpnUpdated(let status):
            next.vpnStatus = status
            return ReduceResult(state: next)
        }
    }

    private func matchingProfile(
        for payload: PairingPayload,
        in profiles: [RemoteHostProfile]
    ) -> RemoteHostProfile? {
        let canonicalId = payload.canonicalProfileId
        return profiles.first {
            $0.id == canonicalId || RemoteHostProfile.canonicalProfileId(for: $0.baseURL) == canonicalId
        }
    }
}

public struct GlobalHaltState: Sendable, Equatable {
    public enum ReleaseStep: Sendable, Equatable {
        case idle
        case step1Review
        case step2ConfirmPhrase
    }

    public var estop: EstopState
    public var releaseStep: ReleaseStep
    public var confirmationInput: String
    public var isSubmitting: Bool
    public var errorMessage: String?

    public init(
        estop: EstopState = .inactive,
        releaseStep: ReleaseStep = .idle,
        confirmationInput: String = "",
        isSubmitting: Bool = false,
        errorMessage: String? = nil
    ) {
        self.estop = estop
        self.releaseStep = releaseStep
        self.confirmationInput = confirmationInput
        self.isSubmitting = isSubmitting
        self.errorMessage = errorMessage
    }
}

public enum GlobalHaltIntent: Sendable, Equatable {
    case refresh
    case engage(reason: String)
    case beginReleaseStep1
    case advanceReleaseStep2
    case updateConfirmationInput(String)
    case confirmRelease
    case cancelRelease
    case updated(EstopState)
    case failed(String)
}

public enum GlobalHaltEffect: Sendable, Equatable {
    case fetchEstop
    case engageEstop(reason: String)
    case releaseEstop(confirmationToken: String)
}

public struct GlobalHaltReducer: MviReducer {
    public init() {}

    public func reduce(
        state: GlobalHaltState,
        intent: GlobalHaltIntent
    ) -> ReduceResult<GlobalHaltState, GlobalHaltEffect> {
        var next = state
        switch intent {
        case .refresh:
            return ReduceResult(state: next, effects: [.fetchEstop])

        case .engage(let reason):
            next.isSubmitting = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.engageEstop(reason: reason)])

        case .beginReleaseStep1:
            guard next.estop.active else { return ReduceResult(state: next) }
            next.releaseStep = .step1Review
            next.confirmationInput = ""
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .advanceReleaseStep2:
            guard next.releaseStep == .step1Review else { return ReduceResult(state: next) }
            next.releaseStep = .step2ConfirmPhrase
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .updateConfirmationInput(let value):
            next.confirmationInput = value
            return ReduceResult(state: next)

        case .confirmRelease:
            guard next.releaseStep == .step2ConfirmPhrase else {
                next.errorMessage = "Complete Step 1 before releasing emergency stop."
                return ReduceResult(state: next)
            }
            next.isSubmitting = true
            next.errorMessage = nil
            return ReduceResult(
                state: next,
                effects: [.releaseEstop(confirmationToken: next.confirmationInput)]
            )

        case .cancelRelease:
            next.releaseStep = .idle
            next.confirmationInput = ""
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .updated(let estop):
            next.estop = estop
            next.isSubmitting = false
            next.releaseStep = .idle
            next.confirmationInput = ""
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .failed(let message):
            next.isSubmitting = false
            next.errorMessage = message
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
