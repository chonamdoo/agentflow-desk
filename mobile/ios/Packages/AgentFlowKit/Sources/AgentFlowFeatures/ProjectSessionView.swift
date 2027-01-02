import AgentFlowAGUI
import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public struct ProjectSessionView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.composerUsageSource) private var usageSource
    @Environment(\.providerDirectory) private var providers
    @Environment(\.composerAccountDirectory) private var accountDirectory
    @State private var conflictSnapshot: WorktreeConflictSnapshot?
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.scrollToEndTrackerOverride) private var scrollToEndOverride
    @Environment(\.naraMotionPausedAt) private var linkPausedAt
    @Environment(\.naraLayoutTier) private var layoutTier
    @Environment(\.naraIsCompactLandscape) private var isCompactLandscape
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private static let bottomAnchorId = "project-session-bottom"
    @State private var checkUsage = CompletionCheckUsageReading()
    private let sessionId: String
    private let projectName: String
    private let initialTitle: String
    private let store: ProjectSessionStore
    private let modelRepository: (any ComposerModelRepository)?
    private let realtimeClient: (any RoomRealtimeClient)?
    private let cachedSession: ProjectSessionSummary?
    private let sessionScope: MobileScope?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let hostId: String?
    private let projectId: String?
    private let workItemsAuthContextKey: String?
    private let workItemsSheetScopeKey: String?
    private let workItemsIsExpired: Bool
    private let workItemsRepository: (any SessionWorkItemsRepository)?
    private let swarmBatchRepository: (any SwarmBatchRepository)?
    private let pmWorkTasksRepository: (any PmWorkTasksRepository)?
    private let inboxRepository: (any InboxRepository)?
    private let projectsStore: ProjectsStore?
    private let connectionStore: ConnectionStore?
    private let recallClient: (any ConversationRecallClientProtocol)?
    private let projectRepository: (any ProjectRepository)?
    private let onOpenSideChat: ((ProjectSessionSummary) -> Void)?
    private let onOpenWorkTaskSession: ((String, String, String, String) -> Void)?
    private let onReturnToParentPm: ((String, String, String) -> Void)?
    private let onInsertIntoParentMainChat: ((String, String) -> Void)?
    private let onOpenProjectDiff: ((String) -> Void)?
    private let onUnblockWorkTask: ((PmWorkTaskUnblockTarget, String?) -> Void)?
    private let onOpenHostSwitcher: (() -> Void)?
    private let hostResourcesStore: HostResourcesStore?
    private let followupsSettings: FollowupsSettings?
    private let hasPendingApproval: Bool
    private let liveSurfaceClient: (any LiveSurfaceClientProtocol)?
    private let secretRequestRepository: (any SecretRequestRepository)?
    private let pendingAgentTarget: (target: SessionAgentTarget, nonce: Int)?
    private let onConsumePendingAgentTarget: (() -> Void)?
    private let onOpenAgentSession: ((String) -> Void)?
    @FocusState private var composerFocused: Bool
    @State private var scrollToEnd = ScrollToEndTracker()
    @State private var lastSeenMessageScope: String = ""
    @State private var lastSeenMessageId: String? = nil
    @FocusState private var sideChatFieldFocused: Bool
    @State private var isRealtimeStreamOpen = false
    @State private var projectSkillTrust: ProjectSkillTrustEvaluation? = nil

    public init(
        sessionId: String,
        projectName: String,
        initialTitle: String,
        store: ProjectSessionStore,
        modelRepository: (any ComposerModelRepository)? = nil,
        realtimeClient: (any RoomRealtimeClient)? = nil,
        cachedSession: ProjectSessionSummary? = nil,
        sessionScope: MobileScope? = .standard,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        hostId: String? = nil,
        projectId: String? = nil,
        workItemsAuthContextKey: String? = nil,
        workItemsSheetScopeKey: String? = nil,
        workItemsIsExpired: Bool = false,
        workItemsRepository: (any SessionWorkItemsRepository)? = nil,
        swarmBatchRepository: (any SwarmBatchRepository)? = nil,
        pmWorkTasksRepository: (any PmWorkTasksRepository)? = nil,
        inboxRepository: (any InboxRepository)? = nil,
        projectsStore: ProjectsStore? = nil,
        connectionStore: ConnectionStore? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        projectRepository: (any ProjectRepository)? = nil,
        onOpenSideChat: ((ProjectSessionSummary) -> Void)? = nil,
        onOpenWorkTaskSession: ((String, String, String, String) -> Void)? = nil,
        onReturnToParentPm: ((String, String, String) -> Void)? = nil,
        onInsertIntoParentMainChat: ((String, String) -> Void)? = nil,
        onOpenProjectDiff: ((String) -> Void)? = nil,
        onUnblockWorkTask: ((PmWorkTaskUnblockTarget, String?) -> Void)? = nil,
        onOpenHostSwitcher: (() -> Void)? = nil,
        hostResourcesStore: HostResourcesStore? = nil,
        followupsSettings: FollowupsSettings? = nil,
        hasPendingApproval: Bool = false,
        liveSurfaceClient: (any LiveSurfaceClientProtocol)? = nil,
        secretRequestRepository: (any SecretRequestRepository)? = nil,
        pendingAgentTarget: (target: SessionAgentTarget, nonce: Int)? = nil,
        onConsumePendingAgentTarget: (() -> Void)? = nil,
        onOpenAgentSession: ((String) -> Void)? = nil
    ) {
        self.sessionId = sessionId
        self.projectName = projectName
        self.initialTitle = initialTitle
        self.store = store
        self.modelRepository = modelRepository
        self.realtimeClient = realtimeClient
        self.cachedSession = cachedSession
        self.sessionScope = sessionScope
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.hostId = hostId
        self.projectId = projectId
        self.workItemsAuthContextKey = workItemsAuthContextKey
        self.workItemsSheetScopeKey = workItemsSheetScopeKey
        self.workItemsIsExpired = workItemsIsExpired
        self.workItemsRepository = workItemsRepository
        self.swarmBatchRepository = swarmBatchRepository
        self.pmWorkTasksRepository = pmWorkTasksRepository
        self.inboxRepository = inboxRepository
        self.projectsStore = projectsStore
        self.connectionStore = connectionStore
        self.recallClient = recallClient
        self.projectRepository = projectRepository
        self.onOpenSideChat = onOpenSideChat
        self.onOpenWorkTaskSession = onOpenWorkTaskSession
        self.onReturnToParentPm = onReturnToParentPm
        self.onInsertIntoParentMainChat = onInsertIntoParentMainChat
        self.onOpenProjectDiff = onOpenProjectDiff
        self.onUnblockWorkTask = onUnblockWorkTask
        self.onOpenHostSwitcher = onOpenHostSwitcher
        self.hostResourcesStore = hostResourcesStore
        self.followupsSettings = followupsSettings
        self.hasPendingApproval = hasPendingApproval
        self.liveSurfaceClient = liveSurfaceClient
        self.secretRequestRepository = secretRequestRepository
        self.pendingAgentTarget = pendingAgentTarget
        self.onConsumePendingAgentTarget = onConsumePendingAgentTarget
        self.onOpenAgentSession = onOpenAgentSession
    }

    public struct SideActionRequestContext: Equatable, Sendable {
        public let generation: UInt64
        public let sessionId: String
        public let hostId: String?
        public let authContextKey: String?
        public let targetId: UUID?

        public init(
            generation: UInt64,
            sessionId: String,
            hostId: String?,
            authContextKey: String?,
            targetId: UUID? = nil
        ) {
            self.generation = generation
            self.sessionId = sessionId
            self.hostId = hostId
            self.authContextKey = authContextKey
            self.targetId = targetId
        }

        public func matches(
            currentGeneration: UInt64,
            currentSessionId: String,
            currentHostId: String?,
            currentAuthContextKey: String?,
            currentTargetId: UUID? = nil,
            isDisconnected: Bool = false,
            requiresRepair: Bool = false
        ) -> Bool {
            !isDisconnected
                && !requiresRepair
                && generation == currentGeneration
                && sessionId == currentSessionId
                && hostId == currentHostId
                && authContextKey == currentAuthContextKey
                && (targetId == nil || targetId == currentTargetId)
        }
    }

    nonisolated public static func liveAuthContextKey(
        propAuthContextKey: String?,
        connectionState: ConnectionState?
    ) -> String? {
        guard let connectionState else { return propAuthContextKey }
        let storeKey = "\(connectionState.activeProfile?.id ?? "offline"):\(connectionState.pairedGeneration):\(connectionState.activeProfile?.scope.rawValue ?? "none"):\(connectionState.shouldPollInForeground ? "1" : "0")"
        if let propAuthContextKey, propAuthContextKey != storeKey {
            return "\(propAuthContextKey)|\(storeKey)"
        }
        return storeKey
    }

    nonisolated public static func canOpenSideChat(
        writable: Bool,
        hasProjectRepository: Bool,
        session: ProjectSessionSummary?,
        capabilities: PhaseBServerCapabilities?,
        providers: ProviderDirectory
    ) -> Bool {
        writable
            && hasProjectRepository
            && session != nil
            && session?.isSideChat != true
            && capabilities?.supportsSideChat == true
            && providers.entry(session?.provider)?.supportsReadOnly == true
    }

    nonisolated public static func sideChatUnavailableReason(
        writable: Bool,
        hasProjectRepository: Bool,
        session: ProjectSessionSummary?,
        capabilities: PhaseBServerCapabilities?,
        providers: ProviderDirectory
    ) -> String? {
        if canOpenSideChat(
            writable: writable,
            hasProjectRepository: hasProjectRepository,
            session: session,
            capabilities: capabilities,
            providers: providers
        ) {
            return nil
        }
        if session?.isSideChat == true {
            return "이미 곁가지 대화에서는 다시 곁가지 질문을 시작할 수 없어요."
        }
        if capabilities?.supportsSideChat != true {
            return "현재 연결된 서버에서 곁가지 질문 기능을 사용할 수 없어요."
        }
        if let reason = sideChatReadOnlyBlockReason(session: session, providers: providers) {
            return reason
        }
        return "지금 연결 상태나 권한에서는 곁가지 질문을 시작할 수 없어요."
    }

    nonisolated public static func sideChatReadOnlyBlockReason(
        session: ProjectSessionSummary?,
        providers: ProviderDirectory
    ) -> String? {
        let entry = providers.entry(session?.provider)
        switch entry?.supportsReadOnly {
        case true?:
            return nil
        case false?:
            return "\(providers.name(for: session?.provider))에서는 읽기 전용 실행을 쓸 수 없어 곁가지 질문을 시작할 수 없어요."
        case nil:
            return "읽기 전용 실행을 지원하는지 확인하지 못해 곁가지 질문을 시작할 수 없어요."
        }
    }

    nonisolated public static func sideChatBanner(
        unavailableMessage: String?,
        sideChatError: String?
    ) -> (title: String, detail: String, identifier: String?)? {
        if let unavailableMessage {
            return (
                title: "곁가지 질문을 시작할 수 없어요",
                detail: unavailableMessage,
                identifier: "session-side-chat-unavailable"
            )
        }
        if let sideChatError {
            return (
                title: "곁가지 질문을 보내지 못했어요",
                detail: sideChatError,
                identifier: nil
            )
        }
        return nil
    }

    private struct SideChatTarget: Identifiable {
        let id = UUID()
        let turnId: String?
        let quote: String?

        init(turnId: String?, quote: String? = nil) {
            self.turnId = turnId
            let clean = quote?.trimmingCharacters(in: .whitespacesAndNewlines)
            self.quote = (clean?.isEmpty == false) ? clean : nil
        }
    }

    private struct PendingSentQuote: Equatable {
        let sessionId: String
        let sendToken: Int
        let quote: String
        let combined: String
        let originalDraft: String
    }

    private var focus: TranscriptFocus?

    func focusing(_ focus: TranscriptFocus) -> ProjectSessionView {
        var view = self
        view.focus = focus
        return view
    }

    var openMovedSession: ((String) -> Void)?
    @State private var pendingChoiceSessionId: String?
    @State private var pendingChoiceDockKey: NaraQuestionDockKey?
    @State private var checkEpoch: UInt64 = 0
    @State private var choiceCheckGenerations: [NaraQuestionDockKey: UInt64] = [:]
    @State private var respondCheckGenerations: [String: UInt64] = [:]
    @State private var questionDockStates: [NaraQuestionDockKey: NaraQuestionDockState] = [:]
    @State private var lastActiveDockKey: NaraQuestionDockKey?
    @State private var sessionViewportHeight: CGFloat = 0
    @State private var composerBarHeight: CGFloat = 0
    @State private var workItemsRefreshToken: UInt64 = 0
    @State private var threadOverviewRefreshNonce: UInt64 = 0
    @State private var threadOverviewRealtimeNonce: UInt64 = 0
    @State private var showRecallSearch = false
    @State private var activeRecallSheetId: String?
    @State private var isVerifyingQuotes = false
    @State private var choosingMaterial = false
    @State private var sideChatTarget: SideChatTarget?
    @State private var sideChatQuestionDraft = ""
    @State private var sideChatDraftsBySessionId: [String: String] = [:]
    @State private var composerQuotesBySessionId: [String: String] = [:]
    @State private var pendingSentQuotesBySessionId: [String: PendingSentQuote] = [:]
    @State private var activeSelectionByMessageId: [String: String] = [:]
    @State private var keyboardAnswerMenuMessageId: String?
    @State private var messageToast = NaraMessageToastState()
    @State private var turnRailBodySize: CGSize = .zero
    @State private var isCreatingSideChat = false
    @State private var sideChatError: String?
    @State private var questionFollowUpNotice: String?
    @State private var sideChatRequestGeneration: UInt64 = 0
    @State private var isForwardingToPm = false
    @State private var pmForwardGeneration: UInt64 = 0
    @State private var activeAuthContextKey: String?
    @State private var activeSessionId: String?
    @State private var answerActionNotice: String?
    @State private var answerActionError: String?
    @State private var loadedFollowupsSettings: FollowupsSettings?
    @State private var hasProposedSwarmBatch = false
    @State private var activeMaterialSheetId: String?
    @State private var cardDeckExpanded = false
    @State private var detailSheet: DetailSheet?
    @State private var showsPushedInfo = false
    @State private var workItemsViewModel = SessionWorkItemsViewModel()
    @State private var activeWorkItemsDestination: SessionWorkItemsDestination?
    @State private var pmWorkTasksModel = PmWorkTasksViewModel()
    @State private var showWorkTasksSheet = false
    @State private var activeWorkTasksSheetId: String?
    @State private var inspectingWorkTaskId: String?
    @State private var inspectingWorkTaskPmSessionId: String?
    @State private var activeWorkTaskDetailSheetId: String?
    @State private var showStopConfirm = false
    @State private var contextHandoffGeneration: UInt64 = 0
    @State private var latestContextHandoff: SessionContextHandoff?
    @State private var contextHandoffFailure: ContextHandoffFailureState?
    @State private var contextHandoffBlockedNotice: String?
    @State private var selectedSubagentItemId: String?
    @State private var pendingTeammateTarget: SessionAgentTarget?
    @State private var liveSurfaceModel = LiveSurfaceMirrorViewModel()
    @State private var secretRequests = SecretRequestModel()
    @State private var htmlArtifactsModel = SessionHtmlArtifactsModel()
    @State private var isKeyboardVisible = false
    @State private var threadOverviewModel = OverviewPanelModel()
    @State private var activeThreadOverviewSheet: OverviewSheetDestination?
    #if canImport(UIKit)
    @State private var hostWindowBox = SessionWindowBox()
    @State private var lastKeyboardEndFrame: CGRect?
    #endif

    private enum DetailSheet: String, Identifiable {
        case queue = "session-queue"
        case subagents = "session-subagents"
        case info = "session-info"

        var id: String { rawValue }
    }

    private static let stopConfirmAlertId = "session-stop-confirm"
    private static let recallSearchSheetId = "session-recall-search"
    private static let materialPickerSheetId = "session-material-picker"
    private static let workTasksListSheetId = "session-pm-work-tasks-list"
    private static let workTaskDetailSheetId = "session-pm-work-task-detail"

    private var activeSessionForWorkTasks: ProjectSessionSummary? {
        store.state.session ?? cachedSession
    }

    private var workTaskParentSessionId: String? {
        guard let session = activeSessionForWorkTasks else { return nil }
        if session.isWorkTask,
           let parent = session.parentSessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !parent.isEmpty {
            return parent
        }
        if session.role == "pm" {
            return sessionId
        }
        return nil
    }

    private var isWorkTaskSession: Bool {
        activeSessionForWorkTasks?.isWorkTask == true
            && activeSessionForWorkTasks?.parentSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
    }

    private var isWorkTaskReadOnlyBlocked: Bool {
        if pmWorkTasksModel.isPastAttempt {
            return true
        }
        guard isWorkTaskSession else {
            return false
        }
        if pmWorkTasksModel.isWorkSessionWriteLocked {
            return true
        }
        return !pmWorkTasksModel.matchesActiveWorkTaskSession(sessionId)
    }

    private func pmWorkTasksCanMutate(state: ProjectSessionState, disconnected: Bool) -> Bool {
        PmWorkTasksViewModel.canMutate(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isOffline: disconnected,
            isArchived: (state.session ?? cachedSession)?.isArchived == true,
            isPastAttempt: pmWorkTasksModel.isPastAttempt,
            isAccessUnavailable: state.accessState.isUnavailable || state.isDeleted,
            isMismatchedOwner: pmWorkTasksModel.isMismatchedOwner,
            isUnlinkedWorkSession: isWorkTaskSession && (pmWorkTasksModel.isUnlinkedWorkSession || pmWorkTasksModel.isWorkSessionWriteLocked || !pmWorkTasksModel.matchesActiveWorkTaskSession(sessionId)),
            isScopeDenied: pmWorkTasksModel.isScopeDenied
        )
    }

    private var pmWorkTasksExplicitlyDisabled: Bool {
        guard case .unavailable(let reason) = projectsStore?.state.serverCapabilities.sessionsPmWorkTasks else {
            return false
        }
        return reason?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
    }

    private func pmWorkTasksShouldLoad() -> Bool {
        PmWorkTasksViewModel.shouldLoad(
            capabilities: projectsStore?.state.serverCapabilities,
            isPmSession: activeSessionForWorkTasks?.role == "pm",
            isWorkTaskWithParent: isWorkTaskSession,
            initialWorkTasks: pmWorkTasksModel.view
        )
    }

    private var workTaskLoadNote: some View {
        let offline = pmWorkTasksModel.loadFailureKind == .offline
        let retry: (() -> Void)? = pmWorkTasksModel.canRetryLoad ? { retryWorkTasksLoad() } : nil
        return NaraNote(
            message: offline ? "연결이 끊겨 작업 목록을 불러오지 못했어요" : "작업 목록을 불러오지 못했어요",
            reason: offline ? nil : pmWorkTasksModel.loadError,
            tone: offline ? .neutral : .failed,
            actionTitle: retry == nil ? nil : NaraCopy.retryAction,
            actionIdentifier: "pm-work-tasks-retry",
            onAction: retry
        )
    }

    @ViewBuilder
    private func workTaskNotes(state: ProjectSessionState) -> some View {
        let detailUnavailable = isWorkTaskSession && pmWorkTasksModel.loadError != nil
            && !pmWorkTasksModel.isFeatureDisabled && !pmWorkTasksModel.isMismatchedOwner
            && !pmWorkTasksModel.isScopeDenied
        if pmWorkTasksModel.shouldShowEmptyListError || detailUnavailable,
           !state.accessState.isUnavailable,
           !(pmWorkTasksModel.loadFailureKind == .offline && state.isOffline && state.errorMessage != nil) {
            workTaskLoadNote
                .accessibilityIdentifier("pm-work-tasks-load-error")
        } else if pmWorkTasksModel.shouldShowScopeDeniedNotice, !state.accessState.isUnavailable {
            NaraNote(
                message: pmWorkTasksModel.loadError ?? "이 프로젝트의 작업 목록에 접근할 수 없어요.",
                tone: .neutral
            )
            .accessibilityIdentifier("pm-work-tasks-scope-denied")
        }

        if isWorkTaskSession,
           let detailError = pmWorkTasksModel.detailError,
           !state.accessState.isUnavailable {
            NaraNote(
                message: "작업 상세를 불러오지 못했어요",
                reason: detailError,
                tone: .failed,
                actionTitle: NaraCopy.retryAction,
                actionIdentifier: "pm-work-tasks-detail-retry",
                onAction: {
                    if let task = pmWorkTasksModel.activeTask {
                        Task {
                            await pmWorkTasksModel.loadDetail(taskId: task.id, repository: pmWorkTasksRepository)
                        }
                    } else {
                        retryWorkTasksLoad()
                    }
                }
            )
            .accessibilityIdentifier("pm-work-tasks-detail-error")
        }

        if isWorkTaskSession && pmWorkTasksModel.isPastAttempt {
            NaraNote(message: "이전 시도의 대화예요. 읽기만 할 수 있어요.", tone: .neutral)
                .accessibilityIdentifier("pm-work-task-past-attempt-note")
        } else if isWorkTaskSession && pmWorkTasksModel.isMismatchedOwner {
            NaraNote(message: "이 프로젝트의 PM 작업 목록과 맞지 않아 변경을 막았어요.", tone: .failed)
        } else if isWorkTaskSession && pmWorkTasksModel.isUnlinkedWorkSession {
            NaraNote(message: "현재 담당 대화와 연결되지 않은 작업 세션이에요. 읽기만 할 수 있어요.", tone: .neutral)
        }

        if isWorkTaskSession, let todo = pmWorkTasksModel.activeTask?.todo {
            PmWorkTaskTodoSummaryBar(todo: todo, taskId: pmWorkTasksModel.activeTask?.id ?? sessionId)
        }

        if let actionError = pmWorkTasksModel.actionError, isWorkTaskSession {
            NaraNote(message: actionError, tone: .failed)
        } else if let actionNotice = pmWorkTasksModel.actionNotice, isWorkTaskSession {
            NaraNote(message: actionNotice, tone: .neutral)
        }
    }

    private func retryWorkTasksLoad() {
        guard let parentPmId = workTaskParentSessionId else { return }
        let offline = isDisconnected(state: store.state)
        if offline {
            store.send(.refresh)
        }
        let allowLoad = pmWorkTasksShouldLoad() && !offline
        Task {
            await pmWorkTasksModel.load(
                hostId: hostId,
                authContextKey: workItemsAuthContextKey,
                expectedProjectId: sessionProjectId,
                pmSessionId: parentPmId,
                currentSessionId: sessionId,
                isWorkTaskSession: isWorkTaskSession,
                repository: pmWorkTasksRepository,
                allowLoad: allowLoad,
                isOffline: offline,
                isFeatureDisabled: pmWorkTasksExplicitlyDisabled,
                forceReloadDetail: true
            )
        }
    }

    private var pmWorkTasksLoadKey: String {
        let caps = projectsStore?.state.serverCapabilities
        let capState = "\(caps?.supportsPmWorkTasks == true ? "1" : "0")"
        let disabledState = "\(pmWorkTasksExplicitlyDisabled ? "1" : "0")"
        let offlineState = "\(isDisconnected(state: store.state) ? "1" : "0")"
        return "\(hostId ?? "")|\(workItemsAuthContextKey ?? "")|\(sessionProjectId ?? "")|\(workTaskParentSessionId ?? "")|\(sessionId)|\(isWorkTaskSession ? "1" : "0")|\(capState)|\(disabledState)|\(offlineState)|\(workItemsRefreshToken)"
    }

    private func openWorkTasksSheet() {
        composerFocused = false
        guard let coordinator = sheetCoordinator else {
            showWorkTasksSheet = true
            return
        }
        guard coordinator.presentSheet(id: Self.workTasksListSheetId) else { return }
        activeWorkTasksSheetId = Self.workTasksListSheetId
        showWorkTasksSheet = true
    }

    private func closeWorkTasksSheet() {
        showWorkTasksSheet = false
        if let id = activeWorkTasksSheetId {
            activeWorkTasksSheetId = nil
            sheetCoordinator?.dismissSheet(id: id)
        }
    }

    private func pmWorkTaskActionDisabledReason(state: ProjectSessionState, disconnected: Bool) -> String? {
        if disconnected {
            return "오프라인 상태에서는 작업을 변경할 수 없어요."
        }
        if (state.session ?? cachedSession)?.isArchived == true {
            return "보관된 대화에서는 작업을 변경할 수 없어요."
        }
        if estopActive {
            return "전체 정지 중이라 작업을 변경할 수 없어요."
        }
        if hostMode == .quarantine || hostMode == .adopting {
            return "호스트 점검 중에는 작업을 변경할 수 없어요."
        }
        if sessionScope != .standard {
            return "보기 전용 연결에서는 작업을 변경할 수 없어요."
        }
        if pmWorkTasksModel.isPastAttempt {
            return "이전 시도에서는 작업을 변경할 수 없어요."
        }
        return nil
    }

    private func triggerWorkTasksAndSwarmRefresh() {
        workItemsRefreshToken &+= 1
    }

    private func continuePmTeamAction() {
        let canMutate = pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state))
        Task {
            await pmWorkTasksModel.continuePmTeam(
                canMutate: canMutate,
                repository: pmWorkTasksRepository,
                onContinued: {
                    store.send(.refresh)
                    triggerWorkTasksAndSwarmRefresh()
                }
            )
        }
    }

    private func resumeWorkTaskAction(_ task: PmWorkTask) {
        let canMutate = pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state))
        Task {
            await pmWorkTasksModel.setPaused(
                false,
                task: task,
                canMutate: canMutate,
                repository: pmWorkTasksRepository,
                onMutated: {
                    triggerWorkTasksAndSwarmRefresh()
                }
            )
        }
    }

    private func handleWorkTaskUnblock(_ target: PmWorkTaskUnblockTarget) {
        guard target.isKnown else { return }
        closeWorkTaskDetailSheet()
        closeWorkTasksSheet()
        let resolvedProjectId = pmWorkTasksModel.view?.projectId ?? sessionProjectId
        onUnblockWorkTask?(target, resolvedProjectId)
    }

    private func openWorkTaskDetailSheet(taskId: String, pmSessionIdOverride: String? = nil) {
        closeWorkTasksSheet()
        composerFocused = false
        let resolvedPmSessionId = pmSessionIdOverride ?? workTaskParentSessionId
        inspectingWorkTaskId = taskId
        inspectingWorkTaskPmSessionId = resolvedPmSessionId
        pmWorkTasksModel.setInspectedTaskId(taskId)
        if let coordinator = sheetCoordinator, coordinator.presentSheet(id: Self.workTaskDetailSheetId) {
            activeWorkTaskDetailSheetId = Self.workTaskDetailSheetId
        }
        Task {
            await pmWorkTasksModel.loadDetail(
                taskId: taskId,
                pmSessionIdOverride: resolvedPmSessionId,
                hostIdOverride: hostId,
                authContextKeyOverride: workItemsAuthContextKey,
                currentSessionIdOverride: sessionId,
                repository: pmWorkTasksRepository
            )
        }
    }

    private func closeWorkTaskDetailSheet() {
        inspectingWorkTaskId = nil
        inspectingWorkTaskPmSessionId = nil
        pmWorkTasksModel.setInspectedTaskId(nil)
        if let id = activeWorkTaskDetailSheetId {
            activeWorkTaskDetailSheetId = nil
            sheetCoordinator?.dismissSheet(id: id)
        }
    }

    private func selectWorkTask(_ task: PmWorkTask) {
        closeWorkTasksSheet()
        if let targetSessionId = task.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !targetSessionId.isEmpty,
           let parentPmId = workTaskParentSessionId {
            let targetProjectId = pmWorkTasksModel.view?.projectId ?? sessionProjectId ?? ""
            onOpenWorkTaskSession?(targetProjectId, targetSessionId, PmWorkTaskTextSanitizer.sanitize(task.title), parentPmId)
            return
        }
        openWorkTaskDetailSheet(taskId: task.id)
    }
    private static let sideChatSheetId = "session-side-chat"

    private func openDetailSheet(_ sheet: DetailSheet) {
        composerFocused = false
        if sheet == .info && focus != nil {
            showsPushedInfo = true
            return
        }
        guard sheetCoordinator?.presentSheet(id: sheet.id) == true else { return }
        detailSheet = sheet
    }

    private func closeDetailSheet() {
        activeWorkItemsDestination = nil
        selectedSubagentItemId = nil
        detailSheet = nil
        for sheet in [DetailSheet.queue, .subagents, .info] {
            sheetCoordinator?.dismissSheet(id: sheet.id)
        }
    }

    private func handleAgentTarget(_ target: SessionAgentTarget) {
        guard target.isNavigable else { return }
        switch target {
        case .run, .unknown:
            return
        case .session(let targetSessionId):
            closeDetailSheet()
            showsPushedInfo = false
            if targetSessionId != sessionId {
                if let onOpenAgentSession {
                    onOpenAgentSession(targetSessionId)
                } else {
                    openMovedSession?(targetSessionId)
                }
            }
        case .task(let targetSessionId, let taskId):
            closeDetailSheet()
            showsPushedInfo = false
            if targetSessionId == sessionId || targetSessionId == workTaskParentSessionId {
                Task { @MainActor in
                    await Task.yield()
                    openWorkTaskDetailSheet(taskId: taskId, pmSessionIdOverride: targetSessionId)
                }
            } else if let onOpenAgentSession {
                onOpenAgentSession(targetSessionId)
            } else {
                openMovedSession?(targetSessionId)
            }
        case .teammate(let targetSessionId, let threadId, let turnId, let itemId):
            closeDetailSheet()
            showsPushedInfo = false
            if targetSessionId == sessionId {
                let subagents = Self.currentSubagents(state: store.state)
                let resolvedId = SessionAgentTargetResolver.resolveTeammateSubagentId(
                    targetItemId: itemId,
                    targetTurnId: turnId,
                    targetThreadId: threadId,
                    in: subagents
                )
                if resolvedId != nil || !subagents.isEmpty {
                    pendingTeammateTarget = nil
                    selectedSubagentItemId = resolvedId
                    Task { @MainActor in
                        await Task.yield()
                        openDetailSheet(.subagents)
                    }
                } else if store.state.isLoading || store.state.isFetching {
                    pendingTeammateTarget = target
                }
            } else if let onOpenAgentSession {
                onOpenAgentSession(targetSessionId)
            } else {
                openMovedSession?(targetSessionId)
            }
        }
    }

    private func resolvedLatestContextHandoff(session: ProjectSessionSummary?) -> SessionContextHandoff? {
        switch (latestContextHandoff, session?.contextHandoff) {
        case let (local?, server?):
            return server.seqIndex >= local.seqIndex ? server : local
        case let (local?, nil):
            return local
        case let (nil, server?):
            return server
        case (nil, nil):
            return nil
        }
    }

    private func resetContextHandoffState() {
        contextHandoffGeneration &+= 1
        latestContextHandoff = nil
        contextHandoffFailure = nil
        contextHandoffBlockedNotice = nil
        if store.state.isContextHandoffInFlight {
            store.send(.setContextHandoffInFlight(false))
        }
    }

    private func openRecallSearch() {
        guard let coordinator = sheetCoordinator,
              coordinator.presentSheet(id: Self.recallSearchSheetId) else { return }
        activeRecallSheetId = Self.recallSearchSheetId
        showRecallSearch = true
    }

    private func closeRecallSearch() {
        showRecallSearch = false
        let sheetId = activeRecallSheetId ?? Self.recallSearchSheetId
        activeRecallSheetId = nil
        sheetCoordinator?.dismissSheet(id: sheetId)
    }

    private func closeMaterialPicker() {
        choosingMaterial = false
        let sheetId = activeMaterialSheetId ?? Self.materialPickerSheetId
        activeMaterialSheetId = nil
        sheetCoordinator?.dismissSheet(id: sheetId)
    }

    private var currentEffectiveHostId: String? {
        if let connectionStore {
            return connectionStore.state.activeProfile?.id
        }
        return hostId
    }

    private var currentEffectiveSessionId: String {
        let stateId = store.state.sessionId
        if !stateId.isEmpty {
            return stateId
        }
        return activeSessionId ?? sessionId
    }

    private var currentEffectiveAuthContextKey: String? {
        Self.liveAuthContextKey(
            propAuthContextKey: activeAuthContextKey ?? workItemsAuthContextKey,
            connectionState: connectionStore?.state
        )
    }

    private func invalidateSideChatRequest() {
        sideChatRequestGeneration &+= 1
        isCreatingSideChat = false
        sideChatFieldFocused = false
    }

    private func openSideChat(turnId: String?, quote: String?) {
        let key = currentEffectiveSessionId
        if !key.isEmpty {
            sideChatQuestionDraft = sideChatDraftsBySessionId[key] ?? ""
        }
        sideChatError = nil
        activeSelectionByMessageId.removeAll()
        if let coordinator = sheetCoordinator,
           coordinator.activeSheetId != Self.sideChatSheetId,
           !coordinator.presentSheet(id: Self.sideChatSheetId) {
            return
        }
        sideChatTarget = SideChatTarget(turnId: turnId, quote: quote)
    }

    private func closeSideChatSheet(force: Bool = false) {
        if !force,
           !NaraMessageActionPolicy.shouldDismissSideChat(
               activeAlertPresent: sheetCoordinator?.activeAlert != nil,
               topOverlayId: sheetCoordinator?.topOverlayId,
               sideChatSheetId: Self.sideChatSheetId
           ) {
            return
        }
        let key = currentEffectiveSessionId
        if !key.isEmpty {
            if sideChatQuestionDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                sideChatDraftsBySessionId.removeValue(forKey: key)
            } else {
                sideChatDraftsBySessionId[key] = sideChatQuestionDraft
            }
        }
        invalidateSideChatRequest()
        sideChatTarget = nil
        sideChatError = nil
        sheetCoordinator?.dismissSheet(id: Self.sideChatSheetId)
    }

    private func handleSideChatDismiss() {
        let key = currentEffectiveSessionId
        if !key.isEmpty {
            if sideChatQuestionDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                sideChatDraftsBySessionId.removeValue(forKey: key)
            } else {
                sideChatDraftsBySessionId[key] = sideChatQuestionDraft
            }
        }
        invalidateSideChatRequest()
        sideChatError = nil
        sheetCoordinator?.dismissSheet(id: Self.sideChatSheetId)
    }

    private func invalidateAnswerSideActions() {
        closeSideChatSheet(force: true)
        pmForwardGeneration &+= 1
        isForwardingToPm = false
        answerActionNotice = nil
        answerActionError = nil
        activeSelectionByMessageId.removeAll()
        keyboardAnswerMenuMessageId = nil
        messageToast.dismiss()
    }

    private func insertSelectedQuote(_ phrase: String) {
        let trimmed = phrase.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return }
        let key = currentEffectiveSessionId
        guard !key.isEmpty else { return }
        composerQuotesBySessionId[key] = trimmed
        activeSelectionByMessageId.removeAll()
        composerFocused = true
        messageToast.show("선택한 구절을 인용했어요.")
    }

    private func resolvePendingSentQuotes(state: ProjectSessionState) {
        let finishedSessionIds = pendingSentQuotesBySessionId.compactMap { sid, pending -> String? in
            let stillInPendingList = state.pendingSubmissionsBySessionId[sid]?.contains(where: { $0.sendToken == pending.sendToken }) == true
            let stillActive = sid == state.sessionId && state.activeSendToken == pending.sendToken
            return (stillInPendingList || stillActive) ? nil : sid
        }
        for sid in finishedSessionIds {
            guard let pending = pendingSentQuotesBySessionId.removeValue(forKey: sid) else {
                continue
            }
            if sid == state.sessionId {
                let failed = state.errorMessage != nil
                    || state.recallSendRefusal != nil
                    || state.materialSendRefusal != nil
                if failed {
                    let resolution = NaraMessageActionPolicy.reconcileQuotedSendFailure(
                        currentDraft: state.composerText,
                        originalDraft: pending.originalDraft,
                        combinedDraft: pending.combined,
                        quote: pending.quote
                    )
                    if resolution.draft != state.composerText {
                        store.send(.updateComposer(resolution.draft))
                    }
                    if resolution.shouldRestoreQuote {
                        composerQuotesBySessionId[sid] = pending.quote
                    } else {
                        composerQuotesBySessionId.removeValue(forKey: sid)
                    }
                } else {
                    composerQuotesBySessionId.removeValue(forKey: sid)
                }
            } else {
                composerQuotesBySessionId.removeValue(forKey: sid)
            }
        }
    }

    private func copyLiveSurfaceScreenshot(_ data: Data) {
        #if os(iOS)
        guard let image = UIImage(data: data) else {
            liveSurfaceModel.setCaptureToast("화면을 복사하지 못했어요")
            return
        }
        UIPasteboard.general.image = image
        liveSurfaceModel.setCaptureToast("화면을 클립보드에 복사했어요")
        #elseif os(macOS)
        guard let image = NSImage(data: data) else {
            liveSurfaceModel.setCaptureToast("화면을 복사하지 못했어요")
            return
        }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.writeObjects([image])
        liveSurfaceModel.setCaptureToast("화면을 클립보드에 복사했어요")
        #endif
    }

    private struct LiveSurfaceContext: Hashable {
        let sessionId: String
        let contextKey: String
        let scope: MobileScope?
        let capabilities: LiveSurfaceCapabilities?
        let isClosed: Bool
    }

    private func liveSurfaceContext(state: ProjectSessionState) -> LiveSurfaceContext {
        LiveSurfaceContext(
            sessionId: sessionId,
            contextKey: "\(hostId ?? "offline")|\(connectionStore?.state.pairedGeneration ?? 0)",
            scope: sessionScope,
            capabilities: projectsStore?.state.serverCapabilities.liveSurface,
            isClosed: (state.session ?? cachedSession)?.isArchived == true
                || (state.sessionId == sessionId && (state.isDeleted || state.accessState.isUnavailable))
        )
    }

    private func liveSurfaceTools(disconnected: Bool) -> [ComposerRoomToolAction] {
        guard liveSurfaceModel.canOpenDevices, !disconnected else { return [] }
        return [
            ComposerRoomToolAction(id: "composer-live-surface-menu-item", title: "실행 화면", systemImage: "globe") {
                composerFocused = false
                Task { await liveSurfaceModel.openDevices(client: liveSurfaceClient) }
            }
        ]
    }

    private func requestStopConfirmation(isTurnInFlight: Bool) {
        guard isTurnInFlight else {
            store.send(.interruptSession)
            return
        }
        guard let coordinator = sheetCoordinator else { return }
        let alert = NaraAlertModel(
            id: Self.stopConfirmAlertId,
            title: "하던 답을 멈출까요?",
            message: "진행 중인 응답만 멈춰요. 이미 받은 내용과 쓰던 글은 그대로 남아요.",
            primaryLabel: "멈추기",
            secondaryLabel: "계속하기"
        )
        if coordinator.presentAlert(alert) {
            showStopConfirm = true
        }
    }

    private func dismissStopConfirmation() {
        guard showStopConfirm else { return }
        showStopConfirm = false
        if sheetCoordinator?.activeAlert?.id == Self.stopConfirmAlertId {
            sheetCoordinator?.dismissAlert()
        }
    }

    private static func normalizedProjectId(_ value: String?) -> String? {
        let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        return trimmed.isEmpty ? nil : trimmed
    }

    private var sessionProjectId: String? {
        Self.normalizedProjectId(projectId)
            ?? Self.normalizedProjectId((store.state.session ?? cachedSession)?.projectId)
    }

    private var materialAccess: ComposerMaterialAccess? {
        guard let projectsStore, let connectionStore, sessionProjectId?.isEmpty == false else { return nil }
        return ComposerMaterialAccess(
            projects: projectsStore,
            connection: connectionStore.state,
            estopActive: estopActive,
            onAttach: { store.send(.attachMaterial($0)) }
        )
    }

    private var openMaterialPicker: (() -> Void)? {
        guard canCompose, !store.state.accessState.isUnavailable, materialAccess?.canAttach == true else { return nil }
        return {
            composerFocused = false
            guard let coordinator = sheetCoordinator,
                  coordinator.presentSheet(id: Self.materialPickerSheetId) else { return }
            activeMaterialSheetId = Self.materialPickerSheetId
            choosingMaterial = true
        }
    }

    private var checkUsageRequest: CompletionCheckUsageRequest {
        let isOpen = store.state.sessionId == sessionId
            && projectsStore?.state.serverCapabilities.supportsCompletionChecks == true
        return CompletionCheckUsageRequest(
            source: usageSource,
            sessionId: sessionId,
            checks: isOpen ? store.state.completionChecks : [],
            attempt: checkUsage.attempt
        )
    }

    private var isReadonlyScope: Bool {
        sessionScope == nil
            || sessionScope == .readonly
            || connectionStore?.state.activeProfile?.scope == .readonly
    }

    private var canCompose: Bool {
        sessionScope != .readonly
            && connectionStore?.state.activeProfile?.scope != .readonly
            && !estopActive
            && hostMode != .quarantine
            && hostMode != .adopting
            && (store.state.session ?? cachedSession)?.isArchived != true
            && connectionStore?.state.requiresRepair != true
            && !store.state.isDeleted
            && !isWorkTaskReadOnlyBlocked
    }

    private func secretRequestContext(state: ProjectSessionState, disconnected: Bool) -> SecretRequestContext {
        SecretRequestContext(
            sessionId: sessionId,
            authContextKey: "\(hostId ?? "")|\(connectionStore?.state.pairedGeneration ?? 0)",
            isReadOnly: isReadonlyScope,
            isArchived: (state.session ?? cachedSession)?.isArchived == true,
            isClosed: state.sessionId == sessionId && (state.isDeleted || state.accessState.isUnavailable),
            blockedReason: SecretRequestContext.blockedReason(
                isConnected: !disconnected, estopActive: estopActive, hostMode: hostMode
            )
        )
    }

    private func htmlArtifactsScope(state: ProjectSessionState, disconnected: Bool) -> SessionHtmlArtifactScope {
        let profile = connectionStore?.state.activeProfile
        let effectiveHostId = hostId ?? profile?.id
        let allowedProjects = (connectionStore?.state.currentDeviceAllowedProjectIds ?? [])
            .sorted()
            .joined(separator: ",")
        let baseKey = Self.liveAuthContextKey(
            propAuthContextKey: workItemsAuthContextKey,
            connectionState: connectionStore?.state
        )
        let liveKey = allowedProjects.isEmpty ? baseKey : "\(baseKey ?? "")|projects:\(allowedProjects)"
        let isAuthorized = connectionStore.map {
            $0.state.activeProfile != nil && !$0.state.requiresRepair
        } ?? (sessionScope != nil && !workItemsIsExpired)
        let isClosed = state.sessionId == sessionId && (state.accessState.isUnavailable || state.isDeleted)
        return SessionHtmlArtifactScope(
            sessionId: sessionId,
            hostId: effectiveHostId,
            origin: profile?.baseURL.absoluteString,
            hostEnvironmentId: profile?.environmentId,
            authContextKey: liveKey,
            pairedGeneration: connectionStore?.state.pairedGeneration ?? 0,
            scope: profile?.scope ?? sessionScope,
            isAuthorized: isAuthorized,
            isOffline: disconnected,
            isAccessUnavailable: isClosed,
            isExpired: workItemsIsExpired
        )
    }

    private func isDisconnected(state: ProjectSessionState) -> Bool {
        let connectionOffline = connectionStore.map {
            $0.state.activeProfile == nil
                || $0.state.requiresRepair
                || ($0.state.health == nil && !$0.state.isCheckingHealth && $0.state.errorMessage != nil)
        } ?? false
        return connectionOffline || state.isOffline || linkPausedAt != nil
    }

    @ViewBuilder
    private func pmWorkTasksRightRail(palette: AgentFlowPalette) -> some View {
        let disconnectedNow = isDisconnected(state: store.state)
        let canMutateNow = pmWorkTasksCanMutate(state: store.state, disconnected: disconnectedNow)
        let disabledReasonNow = pmWorkTaskActionDisabledReason(state: store.state, disconnected: disconnectedNow)
        let unblockHandler: ((PmWorkTaskUnblockTarget) -> Void)? = onUnblockWorkTask != nil
            ? { handleWorkTaskUnblock($0) }
            : nil
        Rectangle()
            .fill(palette.line)
            .frame(width: AgentFlowBorder.hairline)
        ScrollView {
            PmWorkTasksListView(
                model: pmWorkTasksModel,
                showsHeader: true,
                isCompactTouch: false,
                activeTaskSessionId: isWorkTaskSession ? sessionId : nil,
                onSelectTask: { selectWorkTask($0) },
                onRetry: { retryWorkTasksLoad() },
                canContinueTeam: canMutateNow,
                continueTeamDisabledReason: disabledReasonNow,
                onContinueTeam: { continuePmTeamAction() },
                canMutateTasks: canMutateNow,
                taskActionDisabledReason: disabledReasonNow,
                onResumeTask: { resumeWorkTaskAction($0) },
                onUnblock: unblockHandler
            )
            .padding(AgentFlowSpace.u3)
        }
        .frame(width: NaraLayoutTier.rightPanelWidth)
        .background(palette.bg)
    }

    @ViewBuilder
    private func swarmPlanSectionView(session: ProjectSessionSummary?, disconnected: Bool) -> some View {
        if session?.role == "pm",
           let resolvedProjectId = sessionProjectId,
           !resolvedProjectId.isEmpty,
           let swarmBatchRepository {
            makeSwarmPlanSection(
                projectId: resolvedProjectId,
                repository: swarmBatchRepository,
                isArchived: session?.isArchived == true,
                disconnected: disconnected
            )
            .hidesScrollToEndPill(id: "swarm-plan", while: hasProposedSwarmBatch)
        }
    }

    private func makeSwarmPlanSection(
        projectId resolvedProjectId: String,
        repository: any SwarmBatchRepository,
        isArchived isArchivedNow: Bool,
        disconnected: Bool
    ) -> SwarmPlanSection {
        let workTasksExpected = pmWorkTasksShouldLoad()
        let canMutateNow = SwarmPlanViewModel.canMutate(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isOffline: disconnected,
            isArchived: isArchivedNow
        )
        let blockedReasonNow = SwarmPlanViewModel.blockedReasonKo(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isOffline: disconnected,
            isArchived: isArchivedNow
        )
        let attachedWorkTasksModel: PmWorkTasksViewModel? = workTasksExpected ? pmWorkTasksModel : nil
        let refreshWorkTasksHandler: (() -> Void)? = workTasksExpected ? { retryWorkTasksLoad() } : nil
        let resumeWorkTaskHandler: ((PmWorkTask) -> Void)? = (workTasksExpected && !isArchivedNow)
            ? { resumeWorkTaskAction($0) }
            : nil
        let mutatedHandler: (() -> Void)? = workTasksExpected ? { retryWorkTasksLoad() } : nil
        let unblockHandler: ((PmWorkTaskUnblockTarget) -> Void)? = onUnblockWorkTask != nil
            ? { handleWorkTaskUnblock($0) }
            : nil
        return SwarmPlanSection(
            projectId: resolvedProjectId,
            authContextKey: workItemsAuthContextKey,
            canMutate: canMutateNow,
            isSessionArchived: isArchivedNow,
            blockedReason: blockedReasonNow,
            refreshTrigger: workItemsRefreshToken,
            repository: repository,
            workTasksModel: attachedWorkTasksModel,
            isWorkTasksExpected: workTasksExpected,
            onRefreshWorkTasks: refreshWorkTasksHandler,
            onResumeWorkTask: resumeWorkTaskHandler,
            onMutated: mutatedHandler,
            onUnblock: unblockHandler,
            onProposedChange: { hasProposedSwarmBatch = $0 }
        )
    }

    @ViewBuilder
    private func pmWorkTasksSheetContent() -> some View {
        let disconnectedNow = isDisconnected(state: store.state)
        let canMutateNow = pmWorkTasksCanMutate(state: store.state, disconnected: disconnectedNow)
        let disabledReasonNow = pmWorkTaskActionDisabledReason(state: store.state, disconnected: disconnectedNow)
        let unblockHandler: ((PmWorkTaskUnblockTarget) -> Void)? = onUnblockWorkTask != nil
            ? { handleWorkTaskUnblock($0) }
            : nil
        NavigationStack {
            ScrollView {
                PmWorkTasksListView(
                    model: pmWorkTasksModel,
                    showsHeader: false,
                    isCompactTouch: layoutTier == .phone,
                    activeTaskSessionId: isWorkTaskSession ? sessionId : nil,
                    onSelectTask: { selectWorkTask($0) },
                    onRetry: { retryWorkTasksLoad() },
                    canContinueTeam: canMutateNow,
                    continueTeamDisabledReason: disabledReasonNow,
                    onContinueTeam: { continuePmTeamAction() },
                    canMutateTasks: canMutateNow,
                    taskActionDisabledReason: disabledReasonNow,
                    onResumeTask: { resumeWorkTaskAction($0) },
                    onUnblock: unblockHandler
                )
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(AgentFlowPalette.resolved(for: colorScheme))
            .navigationTitle("작업 목록")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: closeWorkTasksSheet)
                }
            }
        }
        #if os(iOS)
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        #endif
    }

    @ViewBuilder
    private func pmWorkTaskDetailSheetContent() -> some View {
        if let taskId = inspectingWorkTaskId {
            let resolvedTask = pmWorkTasksModel.tasks.first(where: { $0.id == taskId })
                ?? (pmWorkTasksModel.selectedDetail?.task.id == taskId ? pmWorkTasksModel.selectedDetail?.task : nil)
            if let task = resolvedTask {
                let detail = pmWorkTasksModel.selectedDetail?.task.id == task.id ? pmWorkTasksModel.selectedDetail : nil
                let disconnectedNow = isDisconnected(state: store.state)
                let unblockHandler: ((PmWorkTaskUnblockTarget) -> Void)? = onUnblockWorkTask != nil
                    ? { handleWorkTaskUnblock($0) }
                    : nil
                PmWorkTaskDetailSheet(
                    task: task,
                    detail: detail,
                    isLoading: pmWorkTasksModel.isLoadingDetail,
                    detailError: pmWorkTasksModel.detailError,
                    actionError: pmWorkTasksModel.actionError,
                    canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: disconnectedNow),
                    isBusy: pmWorkTasksModel.busyTaskId == task.id,
                    connectionStale: disconnectedNow || pmWorkTasksModel.connectionStale || pmWorkTasksModel.detailRefreshPendingAfterReconnect,
                    onUnblock: unblockHandler,
                    onPause: {
                        Task {
                            await pmWorkTasksModel.setPaused(
                                true,
                                task: task,
                                canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                repository: pmWorkTasksRepository,
                                onMutated: { triggerWorkTasksAndSwarmRefresh() }
                            )
                        }
                    },
                    onResume: {
                        Task {
                            await pmWorkTasksModel.setPaused(
                                false,
                                task: task,
                                canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                repository: pmWorkTasksRepository,
                                onMutated: { triggerWorkTasksAndSwarmRefresh() }
                            )
                        }
                    },
                    onOpenSession: { sid, title in
                        closeWorkTaskDetailSheet()
                        guard let parentPmId = inspectingWorkTaskPmSessionId ?? workTaskParentSessionId else { return }
                        let targetProjectId = pmWorkTasksModel.view?.projectId ?? sessionProjectId ?? ""
                        onOpenWorkTaskSession?(targetProjectId, sid, PmWorkTaskTextSanitizer.sanitize(title), parentPmId)
                    },
                    onClose: closeWorkTaskDetailSheet,
                    onRetry: pmWorkTasksModel.detailError != nil ? {
                        Task {
                            await pmWorkTasksModel.loadDetail(
                                taskId: task.id,
                                pmSessionIdOverride: inspectingWorkTaskPmSessionId ?? workTaskParentSessionId,
                                hostIdOverride: hostId,
                                authContextKeyOverride: workItemsAuthContextKey,
                                currentSessionIdOverride: sessionId,
                                repository: pmWorkTasksRepository
                            )
                        }
                    } : nil
                )
            } else {
                NaraSheet(title: "작업 상세", onClose: closeWorkTaskDetailSheet) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        if let detailError = pmWorkTasksModel.detailError {
                            NaraNote(
                                message: "작업 상세를 불러오지 못했어요",
                                reason: detailError,
                                tone: .failed,
                                actionTitle: NaraCopy.retryAction,
                                actionIdentifier: "pm-work-task-preview-retry",
                                onAction: {
                                    Task {
                                        await pmWorkTasksModel.loadDetail(
                                            taskId: taskId,
                                            pmSessionIdOverride: inspectingWorkTaskPmSessionId ?? workTaskParentSessionId,
                                            hostIdOverride: hostId,
                                            authContextKeyOverride: workItemsAuthContextKey,
                                            currentSessionIdOverride: sessionId,
                                            repository: pmWorkTasksRepository
                                        )
                                    }
                                }
                            )
                        } else {
                            ProgressView("작업 상세를 불러오는 중…")
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                    }
                    .padding(.top, AgentFlowSpace.u2)
                }
            }
        }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollViewReader { proxy in
            HStack(spacing: 0) {
                conversation(proxy: proxy).modifier(SearchHitScroll(
                    focus: focus,
                    proxy: proxy,
                    isShown: store.state.messages.contains { $0.id == focus?.anchorMessageId }
                ))
                if layoutTier.docksRightPanelInline && pmWorkTasksModel.shouldShowTaskList {
                    pmWorkTasksRightRail(palette: palette)
                }
            }
            .worktreeConflicts(
                projectId: (store.state.session ?? cachedSession)?.projectId ?? projectId,
                sessionId: sessionId,
                isEnabled: (store.state.session ?? cachedSession)?.isArchived != true,
                into: $conflictSnapshot
            )
            .modifier(SessionHtmlArtifactsLifecycle(
                model: htmlArtifactsModel,
                scope: htmlArtifactsScope(state: store.state, disconnected: isDisconnected(state: store.state)),
                refreshToken: workItemsRefreshToken,
                workspace: connectionStore?.state.workspace
            ))
        }
    }

    static func turnJumpRailSnapshot(
        for sessionId: String,
        state: ProjectSessionState,
        sessionScope: MobileScope?
    ) -> (items: [TurnJumpRailItem], isScopeRevoked: Bool) {
        let matchesSession = state.sessionId == sessionId
        let items = matchesSession
            ? TurnJumpRailItem.fromSessionMessages(
                state.messages.filter { !($0.role == .user && $0.turnState == .queued) }
            )
            : []
        let isScopeRevoked = sessionScope == nil
            || (matchesSession && (state.accessState.isUnavailable || state.isDeleted))
        return (items, isScopeRevoked)
    }

    @ViewBuilder
    private func conversationContent(proxy: ScrollViewProxy) -> some View {
        let activeScrollToEnd = scrollToEndOverride ?? scrollToEnd
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let session = state.session ?? cachedSession
        let resolvedTitle = session?.title.isEmpty == false ? session!.title : initialTitle
        let isTurnInFlight = state.isTurnInFlight
            || (state.session == nil && cachedSession?.isActiveTurn == true)
        let requiresRepair = connectionStore?.state.requiresRepair ?? false
        let disconnected = isDisconnected(state: state)
        let turnTransitionKey = "\(sessionId)|\(isTurnInFlight)|\(state.session?.status ?? "")"
        let dockedRespond = activeRespondQuestion(state: state)
        let dockedA2Ui = dockedRespond == nil ? activeA2UiQuestion(state: state) : nil
        let activeDockKey: NaraQuestionDockKey? = dockedRespond.map { .respond(requestId: $0.requestId) }
            ?? dockedA2Ui.map { .a2ui(messageId: $0.messageId, blockId: $0.payload.id) }
        let isDockExpanded = activeDockKey.map { !(questionDockStates[$0]?.isCollapsed ?? false) } ?? false
        let hidesAuxForDock = isDockExpanded && (layoutTier == .phone || isCompactLandscape)
        let liveActivityState = Self.liveActivityState(
            liveSurfaceModel: liveSurfaceModel,
            state: state,
            isDisconnected: disconnected,
            isKeyboardVisible: isKeyboardVisible,
            isHiddenByDock: hidesAuxForDock
        )

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if state.accessState.isUnavailable {
                    NaraNote(
                        message: "이 휴대폰에서 볼 수 없거나 없어진 대화예요",
                        reason: "권한이 바뀌었거나 삭제됐을 수 있어요. 이미 받은 내용과 쓰던 글은 그대로 남아 있어요.",
                        tone: .neutral,
                        actionTitle: "다시 확인",
                        actionIdentifier: "session-unavailable-retry",
                        onAction: {
                            store.send(.forceRefresh)
                            workItemsRefreshToken &+= 1
                        }
                    )
                    .accessibilityIdentifier("session-unavailable-banner")
                }
                if focus?.hasEarlierTurns == true { SearchHitWindowLine() }

                SessionMetaNotes(
                    subagentNote: ProviderStreamNotes.subagent(providers.entry(session?.provider)?.liveSubagentStream),
                    supplements: state.supplements,
                    isArchived: session?.isArchived == true,
                    isTurnInFlight: isTurnInFlight
                )

                WorktreeConflictNote(conflicts: conflictSnapshot?.conflicts ?? [])

                workTaskNotes(state: state)

                if isWorkTaskSession,
                   !pmWorkTasksModel.isPastAttempt,
                   let detail = pmWorkTasksModel.activeTaskDetail,
                   let request = detail.request {
                    PmWorkTaskRequestCard(
                        task: detail.task,
                        request: request,
                        canMutate: pmWorkTasksCanMutate(state: state, disconnected: disconnected),
                        isBusy: pmWorkTasksModel.busyRequestId == request.id,
                        onApproveDecision: { decision, reason in
                            Task {
                                await pmWorkTasksModel.respondApproval(
                                    request: request,
                                    decision: decision,
                                    denialReason: reason,
                                    canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                    inboxRepository: inboxRepository,
                                    workTasksRepository: pmWorkTasksRepository,
                                    onMutated: {
                                        store.send(.refresh)
                                        triggerWorkTasksAndSwarmRefresh()
                                    }
                                )
                            }
                        },
                        onAnswerQuestion: { response in
                            Task {
                                await pmWorkTasksModel.respondQuestion(
                                    request: request,
                                    response: response,
                                    canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                    projectRepository: projectRepository,
                                    workTasksRepository: pmWorkTasksRepository,
                                    onMutated: {
                                        store.send(.refresh)
                                        triggerWorkTasksAndSwarmRefresh()
                                    }
                                )
                            }
                        }
                    )
                }

                if isWorkTaskSession,
                   let detail = pmWorkTasksModel.activeTaskDetail,
                   detail.hasAttemptsField,
                   !detail.attempts.isEmpty {
                    let activeScopeMatches = (pmWorkTasksModel.activeTask.map { $0.scopeKey == detail.task.scopeKey } ?? true)
                        && !pmWorkTasksModel.isMismatchedOwner
                        && !pmWorkTasksModel.isScopeDenied
                    let attemptsReadError = pmWorkTasksModel.detailError != nil || pmWorkTasksModel.loadError != nil
                    PmWorkTaskPastAttemptsSection(
                        taskId: detail.task.id,
                        completion: detail.task.completion,
                        scopeMatches: activeScopeMatches,
                        connectionStale: disconnected || pmWorkTasksModel.connectionStale || pmWorkTasksModel.detailRefreshPendingAfterReconnect || attemptsReadError,
                        readError: attemptsReadError,
                        attempts: detail.attempts,
                        onOpenAttempt: { attemptSessionId in
                            guard let parentPmId = workTaskParentSessionId else { return }
                            let targetProjectId = pmWorkTasksModel.view?.projectId ?? sessionProjectId ?? ""
                            onOpenWorkTaskSession?(targetProjectId, attemptSessionId, "\(PmWorkTaskTextSanitizer.sanitize(detail.task.title)) · 지난 시도", parentPmId)
                        }
                    )
                }

                swarmPlanSectionView(session: session, disconnected: disconnected)

                if !state.activityCards.isEmpty {
                    activityCardsSection(state.activityCards, palette: palette)
                }

                if state.isOffline, state.errorMessage != nil, !state.accessState.isUnavailable {
                    if linkPausedAt == nil {
                        ConversationDisconnectedNote {
                            store.send(.refresh)
                            workItemsRefreshToken &+= 1
                        }
                    }
                } else if let errorMessage = state.errorMessage, !state.accessState.isUnavailable {
                    NaraNote(
                        message: "대화를 불러오지 못했어요",
                        reason: errorMessage,
                        tone: .failed,
                        actionTitle: state.messages.isEmpty ? NaraCopy.retryAction : nil,
                        onAction: state.messages.isEmpty ? {
                            store.send(.refresh)
                            workItemsRefreshToken &+= 1
                        } : nil
                    )
                }

                if let queueNotice = state.queueNotice, !queueNotice.isEmpty {
                    NaraNote(message: queueNotice, tone: .neutral)
                        .accessibilityIdentifier("session-queue-notice")
                }

                if (state.isLoading || state.isFetching || state.sessionId != sessionId) && state.messages.isEmpty {
                    ConversationLoadingSkeleton()
                } else if state.messages.isEmpty && state.userQuestions.isEmpty && state.errorMessage == nil && !state.accessState.isUnavailable {
                    EmptyStateCard(
                        title: "아직 대화 내용이 없어요",
                        detail: "아래 입력창에서 메시지를 보내 대화를 이어갈 수 있어요."
                    )
                }

                if let answerActionError {
                    NaraNote(
                        message: "답변 작업을 완료하지 못했어요",
                        reason: answerActionError,
                        tone: .failed,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { self.answerActionError = nil }
                    )
                } else if let answerActionNotice {
                    NaraNote(message: answerActionNotice, tone: .neutral)
                }
                messagesListSection(
                    state: state,
                    session: session,
                    isTurnInFlight: isTurnInFlight,
                    disconnected: disconnected,
                    palette: palette
                )

                MovedSessionCard(destination: state.movedToBySessionId[sessionId], open: openMovedSession)
                Color.clear
                    .frame(height: 0)
                    .id(Self.bottomAnchorId)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowSpace.u4)
            #if os(iOS)
            .background(ChatBottomAnchor(
                snapToBottomToken: state.nextSendToken,
                isEnabled: focus?.followsLatest(sendToken: state.nextSendToken) ?? true,
                tracker: activeScrollToEnd
            ))
            #endif
        }
        .onGeometryChange(for: CGSize.self) { $0.size } action: { size in
            turnRailBodySize = size
        }
        #if os(macOS)
        .overlay(alignment: .leading) {
            let turnRail = Self.turnJumpRailSnapshot(
                for: sessionId,
                state: state,
                sessionScope: sessionScope
            )
            TurnJumpRail(
                scope: .session(sessionId),
                items: turnRail.items,
                isAuthRevoked: requiresRepair,
                isScopeRevoked: turnRail.isScopeRevoked,
                bodySize: turnRailBodySize,
                isTouchOnly: false,
                onJump: { item in
                    if reduceMotion {
                        proxy.scrollTo(item.id, anchor: .top)
                    } else {
                        withAnimation(.easeOut(duration: AgentFlowDuration.d2)) {
                            proxy.scrollTo(item.id, anchor: .top)
                        }
                    }
                }
            )
        }
        #elseif os(iOS)
        .onChange(
            of: (sessionScope == nil || (state.sessionId == sessionId && (state.accessState.isUnavailable || state.isDeleted)))
                ? sessionId
                : nil,
            initial: true
        ) { _, revokedSessionId in
            guard let revokedSessionId else { return }
            TurnJumpBookmarkStore.shared.clear(scope: .session(revokedSessionId))
        }
        #endif
        .overlay(alignment: .bottom) {
            ZStack(alignment: .bottom) {
                Color.clear
                    .frame(width: 120, height: AgentFlowComponentSize.composerButton)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .global) } action: { activeScrollToEnd.pillMoved(to: $0) }
                NaraLiveActivityScrollDock(
                    state: liveActivityState,
                    isScrolledUp: activeScrollToEnd.isShown,
                    hasNewResponse: activeScrollToEnd.hasNewResponse,
                    isKeyboardVisible: isKeyboardVisible,
                    isHiddenByDock: hidesAuxForDock,
                    onOpenDevices: {
                        composerFocused = false
                        if liveSurfaceModel.activeSurface != nil {
                            liveSurfaceModel.openOverlay(client: liveSurfaceClient)
                        } else {
                            Task { await liveSurfaceModel.openDevices(client: liveSurfaceClient) }
                        }
                    },
                    onOpenAgents: {
                        openDetailSheet(.subagents)
                    },
                    onScrollToBottom: {
                        activeScrollToEnd.clearNewResponse()
                        if let jump = activeScrollToEnd.jump {
                            jump()
                        } else if reduceMotion {
                            proxy.scrollTo(Self.bottomAnchorId, anchor: .bottom)
                        } else {
                            withAnimation(.easeOut(duration: 0.2)) {
                                proxy.scrollTo(Self.bottomAnchorId, anchor: .bottom)
                            }
                        }
                    }
                )
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowSpace.u2)
        }
        .onChange(of: !state.messages.isEmpty, initial: true) { _, enabled in
            activeScrollToEnd.setEnabled(enabled)
        }
        .onChange(of: state.messages.last?.id, initial: true) { _, latestId in
            if lastSeenMessageScope != state.sessionId {
                lastSeenMessageScope = state.sessionId
                lastSeenMessageId = latestId
                activeScrollToEnd.clearNewResponse()
                return
            }
            if let latestId, latestId != lastSeenMessageId {
                lastSeenMessageId = latestId
                activeScrollToEnd.markNewResponse()
            }
        }
        .environment(activeScrollToEnd)
        .refreshable {
            store.send(.forceRefresh)
            checkUsage.retryIfFailed()
            workItemsRefreshToken &+= 1
            await liveSurfaceModel.refreshSurfaces(client: liveSurfaceClient)
        }
        .naraScrollEdgeFade(
            surface: palette.bg,
            showsTop: !state.messages.isEmpty,
            showsBottom: false,
            topHeight: AgentFlowSpace.u5
        )
        .scrollDismissesKeyboard(.immediately)
        .screenBackground(palette)
        .modifier(ReadFinishedAnswers(moment: .session(hostId: hostId, sessionId: sessionId, state: state)))
        .navigationTitle(resolvedTitle)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        .navigationBarBackButtonHidden()
        .background(InteractivePopGestureEnabler())
        #endif
        .toolbar {
            #if os(iOS)
            ProjectSessionBackToolbarItem(color: palette.fg) { dismiss() }
            #endif
            ToolbarItem(placement: .principal) {
                SessionHeaderTitle(
                    title: resolvedTitle,
                    subtitle: "",
                    onOpenHost: {
                        composerFocused = false
                        openDetailSheet(.info)
                    }
                )
            }
            if !layoutTier.docksRightPanelInline && layoutTier != .phone && pmWorkTasksModel.shouldShowTaskList {
                #if os(iOS)
                ToolbarItem(placement: .topBarTrailing) {
                    Button("작업 \(pmWorkTasksModel.tasks.count)") {
                        openWorkTasksSheet()
                    }
                    .font(AgentFlowFont.xxs.weight(.medium).monospacedDigit())
                    .accessibilityIdentifier("pm-work-tasks-toggle")
                }
                #else
                ToolbarItem(placement: .automatic) {
                    Button("작업 \(pmWorkTasksModel.tasks.count)") {
                        openWorkTasksSheet()
                    }
                    .font(AgentFlowFont.xxs.weight(.medium).monospacedDigit())
                    .accessibilityIdentifier("pm-work-tasks-toggle")
                }
                #endif
            }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(spacing: 0) {
                if isWorkTaskSession, let parentPmId = workTaskParentSessionId {
                    let activeTask = pmWorkTasksModel.activeTask
                    let canMutateTask = pmWorkTasksCanMutate(state: state, disconnected: disconnected)
                    PmWorkTaskBackBar(
                        task: activeTask,
                        unreadCount: pmWorkTasksModel.unreadPmAnswerCount,
                        canMutate: canMutateTask,
                        isBusy: activeTask != nil && pmWorkTasksModel.busyTaskId == activeTask?.id,
                        continueDisabledReason: pmWorkTaskActionDisabledReason(state: state, disconnected: disconnected),
                        onBackToPm: {
                            let targetProjectId = pmWorkTasksModel.view?.projectId ?? sessionProjectId ?? ""
                            onReturnToParentPm?(targetProjectId, parentPmId, projectName)
                        },
                        onPause: {
                            guard let activeTask else { return }
                            Task {
                                await pmWorkTasksModel.setPaused(
                                    true,
                                    task: activeTask,
                                    canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                    repository: pmWorkTasksRepository,
                                    onMutated: { triggerWorkTasksAndSwarmRefresh() }
                                )
                            }
                        },
                        onResume: {
                            guard let activeTask else { return }
                            Task {
                                await pmWorkTasksModel.setPaused(
                                    false,
                                    task: activeTask,
                                    canMutate: pmWorkTasksCanMutate(state: store.state, disconnected: isDisconnected(state: store.state)),
                                    repository: pmWorkTasksRepository,
                                    onMutated: { triggerWorkTasksAndSwarmRefresh() }
                                )
                            }
                        }
                    )
                }
                if let focus { SearchHitNotice(focus: focus) }
            }
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: activeDockKey != nil ? 0 : AgentFlowLayout.decisionCardGap) {
                if !hidesAuxForDock {
                    cardDeckSection(state: state, isTurnInFlight: isTurnInFlight, disconnected: disconnected, palette: palette)
                    queuedMessagesSection(state: state, session: session, disconnected: disconnected, palette: palette)
                    if !liveSurfaceModel.isPresented, let notice = liveSurfaceModel.errorMessage, !notice.isEmpty {
                        NaraNote(
                            message: notice,
                            tone: .neutral,
                            actionTitle: "닫기",
                            actionIdentifier: "live-surface-session-notice-dismiss",
                            onAction: { liveSurfaceModel.clearErrorMessage() }
                        )
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .accessibilityIdentifier("live-surface-session-notice")
                    }
                }
                let dockViewportHeight: CGFloat = {
                    guard sessionViewportHeight > 0 else { return 0 }
                    let reserved = composerBarHeight > 0 ? composerBarHeight : AgentFlowComponentSize.composerMinHeight
                    return max(0, sessionViewportHeight - reserved)
                }()
                let dockStopAction: (() -> Void)? = (canCompose && !disconnected && !state.accessState.isUnavailable && !state.isInterrupting && isTurnInFlight) ? {
                    requestStopConfirmation(isTurnInFlight: true)
                } : nil
                if let dockedRespond {
                    let respondKey = NaraQuestionDockKey.respond(requestId: dockedRespond.requestId)
                    let respondArchived = (state.session ?? cachedSession)?.isArchived == true
                    SessionQuestionCard(
                        item: dockedRespond,
                        draft: state.questionDrafts[dockedRespond.requestId] ?? SessionQuestionDraft(),
                        phase: state.questionPhases[dockedRespond.requestId],
                        blockedReason: SessionQuestionCard.blockedReason(
                            sessionScope: sessionScope,
                            isConnected: !disconnected,
                            estopActive: estopActive,
                            hostMode: hostMode,
                            isArchived: respondArchived
                        ),
                        isEditLocked: SessionQuestionCard.editLocked(
                            sessionScope: sessionScope,
                            estopActive: estopActive,
                            hostMode: hostMode,
                            isArchived: respondArchived
                        ),
                        dockState: questionDockBinding(for: respondKey),
                        isCompactLandscape: isCompactLandscape,
                        viewportHeight: dockViewportHeight,
                        isStopping: state.isInterrupting,
                        onStop: dockStopAction,
                        onCheckOutcome: { checkRespondQuestionOutcome(item: dockedRespond) },
                        send: { store.send($0) }
                    )
                    .frame(maxWidth: layoutTier == .phone ? .infinity : AgentFlowComponentSize.composerMaxWidth)
                    .frame(maxWidth: .infinity)
                    .hidesScrollToEndPill(id: "question-\(dockedRespond.requestId)", while: true)
                } else if let dockedA2Ui {
                    let a2uiKey = NaraQuestionDockKey.a2ui(messageId: dockedA2Ui.messageId, blockId: dockedA2Ui.payload.id)
                    let a2uiArchived = (state.session ?? cachedSession)?.isArchived == true
                    let a2uiScope: MobileScope? = isReadonlyScope ? (sessionScope == nil ? nil : .readonly) : sessionScope
                    let a2uiEditLocked = SessionQuestionCard.editLocked(
                        sessionScope: a2uiScope,
                        estopActive: estopActive,
                        hostMode: hostMode,
                        isArchived: a2uiArchived
                    )
                        || state.accessState.isUnavailable
                        || state.isDeleted
                    let a2uiSendLocked = !canCompose
                        || disconnected
                        || isTurnInFlight
                        || state.isDeleted
                        || state.isSendBusy
                    let sessionOutcomes = state.choiceOutcomesBySessionId[sessionId] ?? [:]
                    let a2uiOutcome = sessionOutcomes[
                        SessionChoiceOutcome.storageKey(messageId: dockedA2Ui.messageId, blockId: dockedA2Ui.payload.id)
                    ]
                    let messageUncertainOutcome = sessionOutcomes.values.first {
                        $0.messageId == dockedA2Ui.messageId && $0.isUncertain
                    }
                    let effectiveOutcome = (a2uiOutcome?.isUncertain == true ? a2uiOutcome : nil)
                        ?? messageUncertainOutcome
                        ?? a2uiOutcome
                    let isChoiceUncertain = effectiveOutcome?.isUncertain == true
                    let isChoiceChecking = effectiveOutcome?.checkState == .checking
                    let checkBlockId = effectiveOutcome?.blockId ?? dockedA2Ui.payload.id
                    let checkDockKey = NaraQuestionDockKey.a2ui(messageId: dockedA2Ui.messageId, blockId: checkBlockId)
                    let checkPayload = checkBlockId == dockedA2Ui.payload.id ? dockedA2Ui.payload : nil
                    let isChoiceInFlight = state.pendingChoiceBySendToken.values.contains {
                        $0.sessionId == sessionId && $0.messageId == dockedA2Ui.messageId
                    }
                    let isChoicePendingHere = (state.sessionId == sessionId
                        && state.isSending
                        && pendingChoiceSessionId == sessionId
                        && pendingChoiceDockKey == a2uiKey)
                        || isChoiceInFlight
                    let a2uiBlockedReason = SessionQuestionCard.blockedReason(
                        sessionScope: a2uiScope,
                        isConnected: !disconnected,
                        estopActive: estopActive,
                        hostMode: hostMode,
                        isArchived: a2uiArchived
                    )
                    NaraQuestionDock(
                        payload: dockedA2Ui.payload,
                        state: questionDockBinding(for: a2uiKey),
                        isLocked: a2uiEditLocked || isChoiceUncertain || isChoiceInFlight,
                        isSendLocked: a2uiSendLocked || isChoiceUncertain || isChoiceInFlight,
                        isSending: isChoicePendingHere,
                        isStopping: state.isInterrupting,
                        isFailed: effectiveOutcome.map { !$0.isUncertain && $0.isFailure } ?? false,
                        phaseNotice: effectiveOutcome?.message,
                        phaseIsFailure: effectiveOutcome?.isFailure ?? false,
                        blockedReason: a2uiBlockedReason,
                        isOutcomeUncertain: isChoiceUncertain,
                        isCheckingOutcome: isChoiceChecking,
                        isCompactLandscape: isCompactLandscape,
                        viewportHeight: dockViewportHeight,
                        onSubmit: { result in
                            guard case .submitMessages(let text) = result,
                                  !a2uiSendLocked,
                                  !a2uiEditLocked,
                                  !isChoiceUncertain,
                                  !isChoiceInFlight else { return }
                            submitA2UiChoice(
                                text: text,
                                messageId: dockedA2Ui.messageId,
                                blockId: dockedA2Ui.payload.id,
                                dockKey: a2uiKey
                            )
                        },
                        onCheckOutcome: {
                            checkA2UiChoiceOutcome(
                                dockKey: checkDockKey,
                                messageId: dockedA2Ui.messageId,
                                blockId: checkBlockId,
                                payload: checkPayload
                            )
                        },
                        onStop: dockStopAction
                    )
                    .frame(maxWidth: layoutTier == .phone ? .infinity : AgentFlowComponentSize.composerMaxWidth)
                    .frame(maxWidth: .infinity)
                    .hidesScrollToEndPill(id: "a2ui-question-\(dockedA2Ui.messageId)-\(dockedA2Ui.payload.id)", while: isDockExpanded)
                }
                let activeDockPayload: NaraQuestionDockPayload? = dockedRespond.map(NaraQuestionDockPayload.from(userQuestion:))
                    ?? dockedA2Ui?.payload
                if layoutTier == .phone && !hidesAuxForDock && pmWorkTasksModel.shouldShowTaskList {
                    PmWorkTasksMobileTriggerBar(
                        count: pmWorkTasksModel.tasks.count,
                        pmSummary: pmWorkTasksModel.view?.pm
                    ) {
                        openWorkTasksSheet()
                    }
                }
                composerBar(
                    state: state,
                    disconnected: disconnected,
                    palette: palette,
                    activeDockPayload: activeDockPayload,
                    activeDockKey: activeDockKey
                )
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                    if abs(composerBarHeight - height) > 0.5 {
                        composerBarHeight = height
                    }
                }
            }
            .preference(key: NaraExpandedQuestionDockPreferenceKey.self, value: activeDockKey != nil && isDockExpanded)
            .onChange(of: activeDockKey, initial: true) { _, nextKey in
                if nextKey != lastActiveDockKey {
                    lastActiveDockKey = nextKey
                    questionFollowUpNotice = nil
                }
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { sessionViewportHeight = $0 }
        #if canImport(UIKit)
        .background(
            SessionWindowTracker(box: hostWindowBox)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
        )
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { notification in
            updateKeyboardVisibility(from: notification)
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            lastKeyboardEndFrame = nil
            isKeyboardVisible = false
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillChangeFrameNotification)) { notification in
            updateKeyboardVisibility(from: notification)
        }
        #endif
        .task(id: liveSurfaceContext(state: state)) {
            let context = liveSurfaceContext(state: store.state)
            guard !context.isClosed else {
                liveSurfaceModel.close()
                return
            }
            await liveSurfaceModel.load(
                sessionId: context.sessionId,
                contextKey: context.contextKey,
                scope: context.scope,
                capabilities: context.capabilities,
                client: liveSurfaceClient
            )
        }
        #if os(iOS)
        .fullScreenCover(
            isPresented: Binding(
                get: { liveSurfaceModel.isPresented },
                set: { if !$0 { liveSurfaceModel.dismiss(client: liveSurfaceClient) } }
            )
        ) {
            LiveSurfaceStageView(
                viewModel: liveSurfaceModel,
                client: liveSurfaceClient,
                onCaptureScreenshot: copyLiveSurfaceScreenshot
            )
        }
        #else
        .sheet(
            isPresented: Binding(
                get: { liveSurfaceModel.isPresented },
                set: { if !$0 { liveSurfaceModel.dismiss(client: liveSurfaceClient) } }
            )
        ) {
            LiveSurfaceStageView(
                viewModel: liveSurfaceModel,
                client: liveSurfaceClient,
                onCaptureScreenshot: copyLiveSurfaceScreenshot
            )
        }
        #endif
        .overlay {
            if showStopConfirm, let alert = sheetCoordinator?.activeAlert, alert.id == Self.stopConfirmAlertId {
                ZStack {
                    Color.black.opacity(AgentFlowOpacity.scrim)
                        .ignoresSafeArea()
                        .onTapGesture { dismissStopConfirmation() }
                    NaraAlert(
                        model: alert,
                        onPrimary: {
                            dismissStopConfirmation()
                            store.send(.interruptSession)
                        },
                        onSecondary: {
                            dismissStopConfirmation()
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                .accessibilityIdentifier("session-stop-confirm-alert")
            }
        }
        .onAppear {
            store.send(.open(sessionId: sessionId, projectName: projectName, cachedSession: cachedSession))
        }
        .task(id: "\(hostId ?? "")|\(sessionId)|\(connectionStore?.state.pairedGeneration ?? 0)|\(disconnected)") {
            guard followupsSettings == nil,
                  !disconnected,
                  let workspace = connectionStore?.state.workspace else { return }
            let fetched = try? await workspace.fetchFollowupsSettings()
            guard !Task.isCancelled else { return }
            loadedFollowupsSettings = fetched
        }
        .task(id: "skill-trust|\(hostId ?? "")|\(sessionProjectId ?? "")|\(connectionStore?.state.pairedGeneration ?? 0)|\(disconnected)") {
            guard let targetProjectId = sessionProjectId,
                  !targetProjectId.isEmpty,
                  !disconnected,
                  let workspace = connectionStore?.state.workspace else {
                projectSkillTrust = nil
                return
            }
            do {
                let snapshot = try await workspace.projectSkillTrust(projectId: targetProjectId)
                guard !Task.isCancelled else { return }
                projectSkillTrust = snapshot.map { ProjectSkillTrustEvaluation.evaluate(trust: $0, isError: false) }
            } catch {
                guard !Task.isCancelled else { return }
                projectSkillTrust = ProjectSkillTrustEvaluation.evaluate(trust: nil, isError: true)
            }
        }
        .onDisappear {
            #if canImport(UIKit)
            lastKeyboardEndFrame = nil
            #endif
            isKeyboardVisible = false
            liveSurfaceModel.close()
            dismissStopConfirmation()
            if !showRecallSearch {
                closeRecallSearch()
            }
            if !choosingMaterial {
                closeMaterialPicker()
            }
            closeDetailSheet()
            closeWorkTasksSheet()
            closeWorkTaskDetailSheet()
            invalidateAnswerSideActions()
        }
        .onChange(of: linkPausedAt) { pausedAt, resumed in
            guard pausedAt != nil, resumed == nil else { return }
            store.send(.refresh)
            workItemsRefreshToken &+= 1
        }
        .onChange(of: turnTransitionKey) { _, _ in
            dismissStopConfirmation()
        }
        .modifier(SecretRequestLifecycle(
            model: secretRequests,
            context: secretRequestContext(state: state, disconnected: disconnected),
            refreshToken: workItemsRefreshToken,
            repository: secretRequestRepository
        ))
        .modifier(FollowMovedSession(store: store, sessionId: sessionId, open: openMovedSession))
        .onChange(of: state.confirmedChoiceCount) { _, _ in
            guard store.state.sessionId == sessionId,
                  pendingChoiceSessionId == sessionId else { return }
            if let pendingKey = pendingChoiceDockKey {
                restoreComposerDraft(for: pendingKey)
            }
            clearPendingChoiceTracking()
        }
        .onChange(of: state.questionPhases) { _, phases in
            guard store.state.sessionId == sessionId else { return }
            for (requestId, phase) in phases {
                switch phase {
                case .sent, .closed:
                    restoreComposerDraft(for: .respond(requestId: requestId))
                case .sending, .failed, .uncertain:
                    break
                }
            }
        }
        .onChange(of: scenePhase) { oldPhase, newPhase in
            liveSurfaceModel.handleScenePhase(newPhase, client: liveSurfaceClient)
            if newPhase == .background {
                htmlArtifactsModel.invalidateAll()
            }
            Self.handleScenePhaseChange(from: oldPhase, to: newPhase, store: store) {
                checkUsage.retryIfFailed()
                workItemsRefreshToken &+= 1
            }
        }
        .onChange(of: hostId) { _, _ in
            closeRecallSearch()
            closeMaterialPicker()
            closeDetailSheet()
            closeWorkTasksSheet()
            closeWorkTaskDetailSheet()
            PmWorkTasksAnswerSeenStore.shared.reset()
            pmWorkTasksModel.resetContext()
            dismissStopConfirmation()
            invalidateAnswerSideActions()
            resetQuestionOutcomeState()
            resetContextHandoffState()
            pendingTeammateTarget = nil
            isVerifyingQuotes = false
            loadedFollowupsSettings = nil
            store.send(.clearSubagentControls)
        }
        .onChange(of: sessionId, initial: true) { oldValue, newValue in
            activeSessionId = newValue
            if oldValue != newValue {
                closeDetailSheet()
                closeWorkTasksSheet()
                closeWorkTaskDetailSheet()
                pmWorkTasksModel.resetContext()
                invalidateAnswerSideActions()
                resetContextHandoffState()
                pendingTeammateTarget = nil
            }
        }
        .onChange(of: workItemsAuthContextKey, initial: true) { oldValue, newValue in
            activeAuthContextKey = newValue
            if oldValue != newValue {
                if oldValue != nil {
                    PmWorkTasksAnswerSeenStore.shared.reset()
                }
                invalidateAnswerSideActions()
                resetQuestionOutcomeState()
            }
        }
        .onChange(of: choosingMaterial) { _, presented in
            if !presented {
                closeMaterialPicker()
            }
        }
        #if os(iOS)
        .fullScreenCover(isPresented: $showRecallSearch, onDismiss: closeRecallSearch) {
            if let projectsStore, let connectionStore {
                TranscriptSearch(
                    store: projectsStore,
                    connection: connectionStore,
                    initialProjectId: sessionProjectId,
                    initialOwnerOnly: true,
                    recallClientOverride: recallClient,
                    onQuoteOnce: { source in
                        guard let currentHostId = hostId ?? connectionStore.state.activeProfile?.id else { return }
                        store.send(.attachQuote(AttachedQuoteDraft(source: source, hostId: currentHostId)))
                    },
                    open: { _, _ in
                        closeRecallSearch()
                    }
                )
                .environment(\.searchHitHost, nil)
            }
        }
        #else
        .sheet(isPresented: $showRecallSearch, onDismiss: closeRecallSearch) {
            if let projectsStore, let connectionStore {
                TranscriptSearch(
                    store: projectsStore,
                    connection: connectionStore,
                    initialProjectId: sessionProjectId,
                    initialOwnerOnly: true,
                    recallClientOverride: recallClient,
                    onQuoteOnce: { source in
                        guard let currentHostId = hostId ?? connectionStore.state.activeProfile?.id else { return }
                        store.send(.attachQuote(AttachedQuoteDraft(source: source, hostId: currentHostId)))
                    },
                    open: { _, _ in
                        closeRecallSearch()
                    }
                )
                .environment(\.searchHitHost, nil)
            }
        }
        #endif
        .sheet(item: $detailSheet, onDismiss: closeDetailSheet) { sheet in
            detailSheetContent(sheet)
        }
        .navigationDestination(isPresented: $showsPushedInfo) {
            sessionInfoView(state: store.state, isPushed: true)
        }
        .onChange(of: showsPushedInfo) { _, isPresented in
            if !isPresented {
                activeWorkItemsDestination = nil
            }
        }
        .onChange(of: sessionId) { oldSessionId, newSessionId in
            #if canImport(UIKit)
            isKeyboardVisible = Self.keyboardIsVisible(
                endFrame: lastKeyboardEndFrame,
                window: hostWindowBox.window
            )
            #else
            isKeyboardVisible = false
            #endif
            activeWorkItemsDestination = nil
            showsPushedInfo = false
            workItemsViewModel.clearDrafts()
            questionDockStates.removeAll()
            lastActiveDockKey = nil
            clearPendingChoiceTracking()
            checkEpoch &+= 1
            if oldSessionId != newSessionId {
                store.send(.resetCheckingQuestionOutcomes(sessionId: oldSessionId))
            }
            activeSelectionByMessageId.removeAll()
            keyboardAnswerMenuMessageId = nil
            closeSideChatSheet(force: true)
        }
    }

    private func attachBatch5ConversationLifecycle<Content: View>(_ content: Content) -> some View {
        let pendingTargetKey = "pending-agent-target-\(pendingAgentTarget?.nonce ?? 0)-\(sessionId)-\(workTaskParentSessionId ?? "")"
        let connectionGen = connectionStore?.state.connectionGeneration ?? 0
        return content
            .onChange(of: connectionGen) { _, _ in
                resetContextHandoffState()
            }
            .task(id: pendingTargetKey) {
                guard let pending = pendingAgentTarget else { return }
                switch pending.target {
                case .task(let targetSessionId, _):
                    guard targetSessionId == sessionId || targetSessionId == workTaskParentSessionId else { return }
                    onConsumePendingAgentTarget?()
                    handleAgentTarget(pending.target)
                case .teammate(let targetSessionId, _, _, _):
                    guard targetSessionId == sessionId else { return }
                    onConsumePendingAgentTarget?()
                    handleAgentTarget(pending.target)
                case .session, .run, .unknown:
                    onConsumePendingAgentTarget?()
                }
            }
            .onChange(of: store.state.observedSubagents) { _, _ in
                guard let pending = pendingTeammateTarget else { return }
                if case .teammate(let targetSessionId, let threadId, let turnId, let itemId) = pending,
                   targetSessionId == sessionId {
                    let subagents = Self.currentSubagents(state: store.state)
                    if !subagents.isEmpty {
                        let resolvedId = SessionAgentTargetResolver.resolveTeammateSubagentId(
                            targetItemId: itemId,
                            targetTurnId: turnId,
                            targetThreadId: threadId,
                            in: subagents
                        )
                        pendingTeammateTarget = nil
                        selectedSubagentItemId = resolvedId
                        openDetailSheet(.subagents)
                    }
                }
            }
            .onChange(of: store.state.isLoading) { _, loading in
                if !loading, pendingTeammateTarget != nil, Self.currentSubagents(state: store.state).isEmpty {
                    pendingTeammateTarget = nil
                }
            }
            .onChange(of: store.state.session?.contextHandoff) { _, serverHandoff in
                if let serverHandoff,
                   let localHandoff = latestContextHandoff,
                   serverHandoff.seqIndex >= localHandoff.seqIndex {
                    latestContextHandoff = nil
                }
            }
    }

    private func conversation(proxy: ScrollViewProxy) -> some View {
        let requiresRepair = connectionStore?.state.requiresRepair ?? false
        let disconnected = isDisconnected(state: store.state)
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let isTurnInFlight = state.isTurnInFlight
            || (state.session == nil && cachedSession?.isActiveTurn == true)
        return attachBatch5ConversationLifecycle(conversationContent(proxy: proxy))
        .onChange(of: requiresRepair) { _, revoked in
            guard revoked else { return }
            composerQuotesBySessionId.removeAll()
            sideChatDraftsBySessionId.removeAll()
            pendingSentQuotesBySessionId.removeAll()
            activeSelectionByMessageId.removeAll()
            keyboardAnswerMenuMessageId = nil
            resetQuestionOutcomeState()
            resetContextHandoffState()
            closeSideChatSheet(force: true)
        }
        .onChange(of: disconnected) { wasDisconnected, nowDisconnected in
            if nowDisconnected {
                recoverCheckingQuestionOutcomesOnDisconnect()
                if workTaskParentSessionId != nil {
                    pmWorkTasksModel.markConnectionStale()
                }
            } else if wasDisconnected, workTaskParentSessionId != nil, pmWorkTasksShouldLoad() {
                Task {
                    await pmWorkTasksModel.forceRefreshAfterReconnect(
                        expectedProjectId: sessionProjectId,
                        repository: pmWorkTasksRepository,
                        allowLoad: true
                    )
                }
            }
        }
        .onChange(of: store.state.activeSendToken) { _, _ in
            resolvePendingSentQuotes(state: store.state)
        }
        .onChange(of: store.state.pendingSubmissionsBySessionId) { _, _ in
            resolvePendingSentQuotes(state: store.state)
        }
        .onChange(of: workItemsSheetScopeKey) { _, _ in
            activeWorkItemsDestination = nil
            showsPushedInfo = false
            workItemsViewModel.clearDrafts()
        }
        .naraMessageToast(messageToast, bottomOffset: composerBarHeight + AgentFlowSpace.u2)
        .sheet(item: $sideChatTarget, onDismiss: handleSideChatDismiss) { target in
            sideChatSheet(target: target, palette: palette)
                .naraMessageToast(messageToast, bottomOffset: AgentFlowSpace.u4)
        }
        .task(id: "\(hostId ?? "")-\(sessionId)-\(connectionStore?.state.pairedGeneration ?? 0)-\(scenePhase == .active)-\(requiresRepair)-\(isTurnInFlight)-\(store.state.isAwaitingReply)-\(store.state.isRealtimeConnected)-\(isRealtimeStreamOpen)") {
            guard scenePhase == .active, !requiresRepair else { return }
            let refresh: @MainActor () -> Void = {
                workItemsRefreshToken &+= 1
            }
            await Self.runSyncLoop(
                sessionId: sessionId,
                store: store,
                cachedSession: cachedSession,
                gateOnRealtimeConnected: realtimeClient != nil && isRealtimeStreamOpen,
                onRefresh: refresh
            )
        }
        .task(id: checkUsageRequest) { await checkUsage.read(checkUsageRequest, from: usageSource) }
        .task(id: "rt-\(hostId ?? "")-\(sessionId)-\(connectionStore?.state.pairedGeneration ?? 0)-\(scenePhase == .active)-\(requiresRepair)") {
            isRealtimeStreamOpen = false
            store.send(.clearFailoverNotice)
            guard scenePhase == .active, !requiresRepair, let realtimeClient else { return }
            for await event in realtimeClient.streamSessionEvents(sessionId: sessionId) {
                if Task.isCancelled { break }
                if case .disconnected = event {
                    isRealtimeStreamOpen = false
                } else {
                    isRealtimeStreamOpen = true
                }
                secretRequests.receive(event)
                Self.handleRealtimeEvent(event, store: store) {
                    workItemsRefreshToken &+= 1
                    Task {
                        await liveSurfaceModel.refreshSurfaces(client: liveSurfaceClient)
                    }
                }
            }
            isRealtimeStreamOpen = false
        }
        .task(id: pmWorkTasksLoadKey) {
            guard let parentPmId = workTaskParentSessionId else {
                pmWorkTasksModel.resetContext()
                return
            }
            let allowLoad = pmWorkTasksShouldLoad() && !disconnected
            await pmWorkTasksModel.load(
                hostId: hostId,
                authContextKey: workItemsAuthContextKey,
                expectedProjectId: sessionProjectId,
                pmSessionId: parentPmId,
                currentSessionId: sessionId,
                isWorkTaskSession: isWorkTaskSession,
                repository: pmWorkTasksRepository,
                allowLoad: allowLoad,
                isOffline: disconnected,
                isFeatureDisabled: pmWorkTasksExplicitlyDisabled
            )
        }
        .task(id: "wt-rt-\(hostId ?? "")-\(workTaskParentSessionId ?? "")-\(connectionStore?.state.pairedGeneration ?? 0)-\(scenePhase == .active)-\(requiresRepair)") {
            guard scenePhase == .active,
                  !requiresRepair,
                  let realtimeClient,
                  let parentPmId = workTaskParentSessionId,
                  pmWorkTasksShouldLoad() else {
                return
            }
            for await event in realtimeClient.streamWorkTasksEvents(sessionId: parentPmId) {
                if Task.isCancelled { break }
                await pmWorkTasksModel.handleRealtimeEvent(
                    event,
                    expectedProjectId: sessionProjectId,
                    repository: pmWorkTasksRepository,
                    allowLoad: pmWorkTasksShouldLoad() && !isDisconnected(state: store.state)
                )
            }
        }
        .sheet(isPresented: $showWorkTasksSheet, onDismiss: closeWorkTasksSheet) {
            pmWorkTasksSheetContent()
        }
        .sheet(
            isPresented: Binding(
                get: { inspectingWorkTaskId != nil },
                set: { if !$0 { closeWorkTaskDetailSheet() } }
            ),
            onDismiss: closeWorkTaskDetailSheet
        ) {
            pmWorkTaskDetailSheetContent()
        }
    }

    @MainActor
    public static func handleScenePhaseChange(
        from oldPhase: ScenePhase,
        to newPhase: ScenePhase,
        store: ProjectSessionStore,
        onRefresh: (@MainActor () -> Void)? = nil
    ) {
        if newPhase != .active {
            store.send(.clearSubagentControls)
            return
        }
        guard oldPhase != .active else { return }
        store.send(.forceRefresh)
        onRefresh?()
    }

    @MainActor
    public static func handleRealtimeEvent(
        _ event: DeskSessionEvent,
        store: ProjectSessionStore,
        onRefresh: (@MainActor () -> Void)? = nil
    ) {
        switch event {
        case .progress(_, let turnId, let label):
            store.send(.realtimeProgress(turnId: turnId, label: label))
        case .terminal(_, let turnId):
            store.send(.realtimeTerminal(turnId: turnId))
            onRefresh?()
        case .resync:
            store.send(.realtimeResync)
            onRefresh?()
        case .changed:
            store.send(.realtimeChanged)
            onRefresh?()
        case .schedulesUpdated(let eventSessionId):
            store.send(.realtimeSchedulesUpdated(sessionId: eventSessionId))
            onRefresh?()
        case .failover(let eventSessionId, let event):
            store.send(.realtimeFailover(sessionId: eventSessionId, event: event))
        case .secretRequestUpdated:
            break
        case .deleted(let eventSessionId):
            store.send(.realtimeDeleted(sessionId: eventSessionId))
        case .subagentUpdated(let eventSessionId, let subagent):
            store.send(.realtimeSubagentUpdated(sessionId: eventSessionId, subagent: subagent))
        case .followupsUpdated(let eventSessionId, let followups):
            store.send(.realtimeFollowupsUpdated(sessionId: eventSessionId, followups: followups))
        case .autonomyUpdated(let eventSessionId, let autonomy):
            store.send(.realtimeAutonomyUpdated(sessionId: eventSessionId, autonomy: autonomy))
        case .pinnedUpdated(let eventSessionId, let pinnedAt):
            store.send(.realtimePinnedUpdated(sessionId: eventSessionId, pinnedAt: pinnedAt))
        case .disconnected(let eventSessionId):
            store.send(.realtimeDisconnected(sessionId: eventSessionId))
        }
    }

    @MainActor
    public static func runSyncLoop(
        sessionId: String,
        store: ProjectSessionStore,
        cachedSession: ProjectSessionSummary?,
        policy: ProjectSessionPollPolicy = .default,
        gateOnRealtimeConnected: Bool = false,
        sleep: @escaping @Sendable (TimeInterval) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        },
        onRefresh: (@MainActor () -> Void)? = nil
    ) async {
        var activePolls = 0
        while !Task.isCancelled {
            let matchesSession = store.state.sessionId == sessionId
            let currentSession = matchesSession ? (store.state.session ?? cachedSession) : cachedSession
            let isActiveTurn = (currentSession?.isActiveTurn == true)
                || (matchesSession && store.state.isTurnInFlight)
            let isAwaitingReply = matchesSession && store.state.isAwaitingReply
            if gateOnRealtimeConnected && store.state.isRealtimeConnected && !isActiveTurn && !isAwaitingReply {
                break
            }
            let step = policy.nextStep(isActiveTurn: isActiveTurn, activePolls: activePolls)
            activePolls = step.nextActivePolls
            do {
                try await sleep(step.delaySeconds)
            } catch {
                break
            }
            if Task.isCancelled { break }
            let postMatches = store.state.sessionId == sessionId
            let postSession = postMatches ? (store.state.session ?? cachedSession) : cachedSession
            let postActive = (postSession?.isActiveTurn == true) || (postMatches && store.state.isTurnInFlight)
            let postAwaiting = postMatches && store.state.isAwaitingReply
            if gateOnRealtimeConnected && store.state.isRealtimeConnected && !postActive && !postAwaiting {
                break
            }
            if store.state.isDeleted { break }
            if store.state.sessionId.isEmpty { continue }
            guard store.state.sessionId == sessionId else { break }
            if !store.state.isLoading && !store.state.isFetching {
                store.send(.refresh)
                onRefresh?()
            }
        }
    }

    nonisolated public static func isSessionActiveForQueue(
        state: ProjectSessionState,
        session: ProjectSessionSummary?,
        cachedSession: ProjectSessionSummary? = nil
    ) -> Bool {
        let resolvedSession = session ?? cachedSession
        guard resolvedSession?.isArchived != true else { return false }
        return state.isTurnInFlight || resolvedSession?.isActiveTurn == true
    }

    nonisolated public static func canRestoreUnsent(
        canCompose: Bool,
        sessionScope: MobileScope?,
        disconnected: Bool,
        state: ProjectSessionState,
        session: ProjectSessionSummary?
    ) -> Bool {
        canCompose
            && sessionScope != nil
            && sessionScope != .readonly
            && !disconnected
            && !state.accessState.isUnavailable
            && !state.isDeleted
            && session?.isArchived != true
    }

    nonisolated static func mappedCompactionPhase(
        for state: ProjectSessionState,
        isTurnInFlight: Bool,
        disconnected: Bool
    ) -> NaraCompactionPhase? {
        if let entry = state.compactionStatusBySessionId[state.sessionId] {
            switch entry.phase {
            case .idle:
                return nil
            case .busy:
                return disconnected ? .interrupted(message: nil) : .busy
            case .done:
                if (state.messages.isEmpty && (state.isLoading || state.isFetching))
                    || entry.isDoneSuperseded(by: state.messages) {
                    return nil
                }
                return isTurnInFlight ? nil : .done
            case .failed(let message):
                return .failed(message: message)
            case .interrupted(let message):
                return .interrupted(message: message)
            }
        }
        if state.compactedSessionId == state.sessionId, !isTurnInFlight {
            return .done
        }
        return nil
    }

    nonisolated public static func turnStateCaption(
        for message: ProjectSessionMessage,
        isSessionActive: Bool
    ) -> String? {
        guard message.role == .user else { return nil }
        switch message.turnState {
        case .sent:
            return nil
        case .queued:
            return isSessionActive ? "답변이 끝나면 이어서 볼게요" : "아직 보내지 않았어요"
        case .cancelled:
            return message.hasAttachments
                ? "보내지 않은 말이에요. 첨부는 다시 골라 주세요."
                : "보내지 않은 말이에요."
        }
    }

    @ViewBuilder
    private func messagesListSection(
        state: ProjectSessionState,
        session: ProjectSessionSummary?,
        isTurnInFlight: Bool,
        disconnected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let choiceSession = state.session ?? cachedSession
        let choiceBlocked = disconnected
            || state.accessState.isUnavailable
            || state.isDeleted
            || sessionScope == nil
            || choiceSession?.isArchived == true
            || isTurnInFlight
            || state.isSendBusy
            || state.isAwaitingReply
        let regularMessages = state.messages.filter { !($0.role == .user && $0.turnState == .queued) }
        let queuedUserMessages = state.messages.filter { $0.role == .user && $0.turnState == .queued }
        let latestChoiceId = ProjectSessionState.latestChoiceMessageId(in: state.messages)
        let isSessionActive = Self.isSessionActiveForQueue(
            state: state,
            session: session,
            cachedSession: cachedSession
        )
        let allowRestoreUnsent = Self.canRestoreUnsent(
            canCompose: canCompose,
            sessionScope: sessionScope,
            disconnected: disconnected,
            state: state,
            session: session
        )
        let usageRequest = checkUsageRequest
        let completionChecks = CompletionCheckPlacement(
            checks: checkUsage.applied(to: state.completionChecks, for: usageRequest),
            returns: state.automaticReturns,
            messageIds: regularMessages.filter { $0.turnState.isSent }.map(\.id),
            isOpen: projectsStore?.state.serverCapabilities.supportsCompletionChecks == true
        )
        let failover = state.sessionId == sessionId ? state.failoverNotice : nil
        let failoverAnchor = failover.flatMap { notice in regularMessages.last { $0.id == notice.anchorMessageId }?.id }
        let canRetryFailover = canCompose
            && !disconnected
            && !state.isSendBusy
            && !state.isTurnInFlight
            && (state.failoverRetryPayload?.hasContent == true)
        let failoverRetryHandler: (() -> Void)? = canRetryFailover ? {
            store.send(.retryFailoverMessage)
        } : nil
        let settledSecrets = SecretRequestPlacement(settled: secretRequests.state.settled, messages: regularMessages)
        earlierTurnsHeader(state: state, palette: palette, disconnected: disconnected)
        questionCards(after: nil, state: state, isConnected: !disconnected)
        secretRequestCards(settledSecrets.leading)
        CompletionCheckList(entries: completionChecks.leading)
        ForEach(regularMessages) { message in
            let isLatest = message.id == latestChoiceId
            if message.id == focus?.resumesAtMessageId { SearchHitGapLine() }
            messageCard(
                message,
                palette: palette,
                canChoose: isLatest && canCompose && !choiceBlocked,
                isDisconnected: disconnected,
                isSessionActive: isSessionActive,
                onRestoreUnsent: allowRestoreUnsent ? { restoreText in
                    let nextDraft = SessionUnsentDraftPolicy.appendUnsentText(restoreText, to: store.state.composerText)
                    store.send(.updateComposer(nextDraft))
                } : nil,
                htmlScope: htmlArtifactsScope(state: state, disconnected: disconnected),
                activeTurnId: state.activeTurnId
            )
            .modifier(SearchHitAnchor(messageId: message.id, focus: focus))
            .id(message.id)
            CompletionCheckList(entries: completionChecks.after(message.id))
            questionCards(after: message.id, state: state, isConnected: !disconnected)
            secretRequestCards(settledSecrets.after(message.id))
            if let failover, message.id == failoverAnchor {
                SessionFailoverLine(
                    events: failover.events,
                    onCancel: { cancelFailoverHandoff() },
                    onRetry: failoverRetryHandler
                )
            }
        }
        CompletionCheckList(entries: completionChecks.trailing)
        if let failover, failoverAnchor == nil {
            SessionFailoverLine(
                events: failover.events,
                onCancel: { cancelFailoverHandoff() },
                onRetry: failoverRetryHandler
            )
        }
        if let sessionHandoff = resolvedLatestContextHandoff(session: session),
           sessionHandoff.hasChain,
           !regularMessages.contains(where: {
               $0.isNotice
                   && $0.noticeCode?.caseInsensitiveCompare(ContextHandoffContract.noticeCode) == .orderedSame
                   && ($0.contextHandoff?.seqIndex == sessionHandoff.seqIndex || $0.contextHandoff == nil)
           }) {
            NaraModelHandoffView(
                chain: sessionHandoff.toModelHandoffChain(providers: providers)
            )
            .accessibilityIdentifier("session-context-handoff-chain")
        }
        if state.isSending {
            let uploadLabel = state.sendingAttachmentCount > 0
                ? "파일 전송 중… (\(state.sendingAttachmentCount)개)"
                : "메시지 전송 중…"
            NaraRun(
                actor: "나",
                summary: uploadLabel,
                timestamp: "방금",
                state: .running,
                detail: { EmptyView() }
            )
        } else if isTurnInFlight {
            turnProgressRow(state: state, session: session)
        }
        secretRequestCards(secretRequests.state.pending)
        if isTurnInFlight, let lock = secretRequests.state.lock {
            ForEach(secretRequests.state.announcedIds, id: \.self) { SecretRequestAnnouncedCard(requestId: $0, lock: lock) }
        }
        let isQueueBusy = state.queueActionMessageId != nil
        let canActOnQueued = canCompose
            && !disconnected
            && !state.accessState.isUnavailable
            && session?.isArchived != true
            && !isQueueBusy
        ForEach(queuedUserMessages) { message in
            let matchedQueued = Self.matchedQueuedMessage(for: message, in: state.queuedMessages)
            if message.id == focus?.resumesAtMessageId { SearchHitGapLine() }
            messageCard(
                message,
                palette: palette,
                canChoose: false,
                isDisconnected: disconnected,
                isSessionActive: isSessionActive,
                onRestoreUnsent: nil,
                matchedQueuedMessage: matchedQueued,
                isQueuedHeld: matchedQueued.map { state.heldQueuedMessageIds.contains($0.id) } ?? false,
                canActOnQueued: canActOnQueued
            )
            .modifier(SearchHitAnchor(messageId: message.id, focus: focus))
            .id(message.id)
        }
    }

    @ViewBuilder
    private func earlierTurnsHeader(
        state: ProjectSessionState,
        palette: AgentFlowPalette,
        disconnected: Bool
    ) -> some View {
        switch state.earlierTurnsState {
        case .idle(let hasMore, _), .loaded(let hasMore, _):
            if hasMore {
                Button {
                    store.send(.loadEarlierTurns)
                } label: {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Image(systemName: "clock.arrow.circlepath")
                            .font(.system(size: AgentFlowComponentSize.iconSm))
                        Text(state.earlierTurnsState.buttonLabelKo)
                            .font(AgentFlowFont.xxs.weight(.medium))
                    }
                    .foregroundStyle(palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.vertical, AgentFlowSpace.u1_5)
                    .background(Capsule(style: .continuous).fill(palette.s2))
                }
                .buttonStyle(.plain)
                .disabled(disconnected)
                .frame(maxWidth: .infinity, alignment: .center)
                .accessibilityIdentifier("session-load-earlier-turns-button")
            }
        case .loading:
            HStack(spacing: AgentFlowSpace.u2) {
                ProgressView()
                    .controlSize(.small)
                Text(state.earlierTurnsState.buttonLabelKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .padding(.vertical, AgentFlowSpace.u1_5)
            .frame(maxWidth: .infinity, alignment: .center)
            .accessibilityIdentifier("session-load-earlier-turns-loading")
        case .end:
            Text(state.earlierTurnsState.buttonLabelKo)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg3)
                .padding(.vertical, AgentFlowSpace.u1)
                .frame(maxWidth: .infinity, alignment: .center)
                .accessibilityIdentifier("session-load-earlier-turns-end")
        case .failed(let message):
            NaraNote(
                message: "이전 턴을 불러오지 못했어요",
                reason: message,
                tone: .failed,
                actionTitle: "다시 시도",
                actionIdentifier: "session-load-earlier-turns-retry",
                onAction: {
                    store.send(.loadEarlierTurns)
                }
            )
            .accessibilityIdentifier("session-load-earlier-turns-failed")
        }
    }

    private func secretRequestCards(_ requests: [SecretRequest]) -> some View {
        ForEach(requests) { request in
            SecretRequestCard(request: request, model: secretRequests)
                .hidesScrollToEndPill(id: "secret-request-\(request.id)", while: secretRequests.state.acceptsInput(request.id))
        }
    }

    private func turnProgressRow(state: ProjectSessionState, session: ProjectSessionSummary?) -> some View {
        TimelineView(.periodic(from: .now, by: 1.0)) { context in
            turnProgressContent(date: context.date, state: state, session: session)
        }
    }

    private func turnProgressContent(date: Date, state: ProjectSessionState, session: ProjectSessionSummary?) -> some View {
        let shownAt = min(date, linkPausedAt ?? date)
        let seconds = shownAt.timeIntervalSince(Self.turnStart(state: state) ?? shownAt)
        let waitsForAnswer = state.userQuestions.contains(where: state.acceptsQuestionInput)
            || secretRequests.state.isWaitingForAnswer
        let baseLabel: String = waitsForAnswer
            ? "답을 기다리고 있어요"
            : (state.liveProgressLabel?.isEmpty == false ? state.liveProgressLabel! : "답을 만들고 있어요")
        let actor = session?.provider.map { ComposerModelFormatters.providerDisplayName($0, providers: providers) } ?? "어시스턴트"
        let runState: NaraRunState = waitsForAnswer ? .waiting("내 답") : .running
        let subagents = Self.currentSubagents(state: state)
        let subagentLabel = subagents.isEmpty ? nil : "하위 작업 \(subagents.count)"
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return NaraRun(
            actor: actor,
            summary: baseLabel,
            timestamp: seconds >= 1 ? DurationCopy.elapsed(seconds: seconds) : "방금",
            progressLabel: subagentLabel,
            state: runState,
            detail: {
                if let subagentLabel {
                    Button {
                        openDetailSheet(.subagents)
                    } label: {
                        NaraRow(title: subagentLabel, state: .normal) {
                            Image(systemName: "person.2")
                                .font(.system(size: AgentFlowComponentSize.iconMd))
                                .foregroundStyle(palette.fg2)
                        }
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("session-run-subagents-button")
                }
            }
        )
    }

    private func questionDockBinding(for key: NaraQuestionDockKey) -> Binding<NaraQuestionDockState> {
        Binding(
            get: { questionDockStates[key] ?? NaraQuestionDockState() },
            set: { questionDockStates[key] = $0 }
        )
    }

    private func captureComposerDraft(for key: NaraQuestionDockKey?) {
        guard key != lastActiveDockKey else { return }
        lastActiveDockKey = key
        guard let key else { return }
        let draft = store.state.composerText
        guard !draft.isEmpty else { return }
        var state = questionDockStates[key] ?? NaraQuestionDockState()
        state.captureComposerDraftIfNeeded(draft)
        questionDockStates[key] = state
    }

    private func restoreComposerDraft(for key: NaraQuestionDockKey) {
        guard var state = questionDockStates[key],
              let saved = state.takeSavedComposerDraft(),
              !saved.isEmpty else {
            return
        }
        questionDockStates[key] = state
        if store.state.composerText.isEmpty {
            store.send(.updateComposer(saved))
        }
    }

    private func clearPendingChoiceTracking() {
        pendingChoiceSessionId = nil
        pendingChoiceDockKey = nil
    }

    private func resetQuestionOutcomeState() {
        clearPendingChoiceTracking()
        checkEpoch &+= 1
        store.send(.resetCheckingQuestionOutcomes(sessionId: sessionId))
    }

    private func recoverCheckingQuestionOutcomesOnDisconnect() {
        guard store.state.sessionId == sessionId else { return }
        let checkingRequestIds = store.state.questionPhases.compactMap { requestId, phase in
            phase.isCheckingOutcome ? requestId : nil
        }
        for requestId in checkingRequestIds {
            respondCheckGenerations[requestId, default: 0] &+= 1
        }
        let sessionOutcomes = store.state.choiceOutcomesBySessionId[sessionId] ?? [:]
        for outcome in sessionOutcomes.values where outcome.isUncertain && outcome.checkState == .checking {
            let key = NaraQuestionDockKey.a2ui(messageId: outcome.messageId, blockId: outcome.blockId)
            choiceCheckGenerations[key, default: 0] &+= 1
        }
        if !checkingRequestIds.isEmpty || sessionOutcomes.values.contains(where: { $0.isUncertain && $0.checkState == .checking }) {
            store.send(.resetCheckingQuestionOutcomes(sessionId: sessionId))
        }
    }

    private func submitA2UiChoice(text: String, messageId: String, blockId: String, dockKey: NaraQuestionDockKey) {
        guard store.state.sessionId == sessionId else { return }
        let previousSessionId = pendingChoiceSessionId
        let previousDockKey = pendingChoiceDockKey
        let expectedToken = store.state.nextSendToken + 1
        pendingChoiceSessionId = sessionId
        pendingChoiceDockKey = dockKey
        store.send(.submitChoiceForCard(text, messageId: messageId, blockId: blockId))
        if store.state.nextSendToken != expectedToken {
            pendingChoiceSessionId = previousSessionId
            pendingChoiceDockKey = previousDockKey
        }
    }

    private func checkRespondQuestionOutcome(item: SessionUserQuestion) {
        guard store.state.sessionId == sessionId,
              case .uncertain(let checkState, _)? = store.state.questionPhases[item.requestId],
              checkState != .checking else {
            return
        }
        guard !isDisconnected(state: store.state),
              connectionStore?.state.requiresRepair != true,
              let projectRepository else {
            store.send(.questionOutcomeChecked(
                sessionId: sessionId,
                requestId: item.requestId,
                result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
            ))
            return
        }
        store.send(.beginQuestionOutcomeCheck(requestId: item.requestId))
        let nextGeneration = (respondCheckGenerations[item.requestId] ?? 0) &+ 1
        respondCheckGenerations[item.requestId] = nextGeneration
        let capturedEpoch = checkEpoch
        let requestContext = SideActionRequestContext(
            generation: nextGeneration,
            sessionId: sessionId,
            hostId: currentEffectiveHostId,
            authContextKey: currentEffectiveAuthContextKey,
            targetId: nil
        )
        Task {
            do {
                let detail = try await projectRepository.fetchSessionDetail(sessionId: requestContext.sessionId)
                guard capturedEpoch == checkEpoch,
                      requestContext.matches(
                          currentGeneration: respondCheckGenerations[item.requestId] ?? 0,
                          currentSessionId: sessionId,
                          currentHostId: currentEffectiveHostId,
                          currentAuthContextKey: currentEffectiveAuthContextKey,
                          currentTargetId: nil,
                          isDisconnected: false,
                          requiresRepair: connectionStore?.state.requiresRepair == true
                      ) else { return }
                if isDisconnected(state: store.state) {
                    store.send(.questionOutcomeChecked(
                        sessionId: requestContext.sessionId,
                        requestId: item.requestId,
                        result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
                    ))
                    return
                }
                let outcome = SessionQuestionPhase.evaluateRespondOutcome(
                    in: detail.userQuestions,
                    requestId: item.requestId,
                    itemId: item.id
                )
                store.send(.questionOutcomeChecked(
                    sessionId: requestContext.sessionId,
                    requestId: item.requestId,
                    result: outcome
                ))
            } catch {
                guard capturedEpoch == checkEpoch,
                      requestContext.matches(
                          currentGeneration: respondCheckGenerations[item.requestId] ?? 0,
                          currentSessionId: sessionId,
                          currentHostId: currentEffectiveHostId,
                          currentAuthContextKey: currentEffectiveAuthContextKey,
                          currentTargetId: nil,
                          isDisconnected: false,
                          requiresRepair: connectionStore?.state.requiresRepair == true
                      ) else { return }
                store.send(.questionOutcomeChecked(
                    sessionId: requestContext.sessionId,
                    requestId: item.requestId,
                    result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
                ))
            }
        }
    }

    private func checkA2UiChoiceOutcome(
        dockKey: NaraQuestionDockKey,
        messageId: String,
        blockId: String,
        payload: NaraQuestionDockPayload?
    ) {
        let storageKey = SessionChoiceOutcome.storageKey(messageId: messageId, blockId: blockId)
        guard store.state.sessionId == sessionId,
              let existing = store.state.choiceOutcomesBySessionId[sessionId]?[storageKey],
              existing.isUncertain,
              existing.checkState != .checking else {
            return
        }
        guard !isDisconnected(state: store.state),
              connectionStore?.state.requiresRepair != true,
              let projectRepository else {
            store.send(.choiceOutcomeChecked(
                sessionId: sessionId,
                messageId: messageId,
                blockId: blockId,
                result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
            ))
            return
        }
        store.send(.beginChoiceOutcomeCheck(sessionId: sessionId, messageId: messageId, blockId: blockId))
        let nextGeneration = (choiceCheckGenerations[dockKey] ?? 0) &+ 1
        choiceCheckGenerations[dockKey] = nextGeneration
        let capturedEpoch = checkEpoch
        let requestContext = SideActionRequestContext(
            generation: nextGeneration,
            sessionId: sessionId,
            hostId: currentEffectiveHostId,
            authContextKey: currentEffectiveAuthContextKey,
            targetId: nil
        )
        Task {
            do {
                let detail = try await projectRepository.fetchSessionDetail(sessionId: requestContext.sessionId)
                guard capturedEpoch == checkEpoch,
                      requestContext.matches(
                          currentGeneration: choiceCheckGenerations[dockKey] ?? 0,
                          currentSessionId: sessionId,
                          currentHostId: currentEffectiveHostId,
                          currentAuthContextKey: currentEffectiveAuthContextKey,
                          currentTargetId: nil,
                          isDisconnected: false,
                          requiresRepair: connectionStore?.state.requiresRepair == true
                      ) else { return }
                if isDisconnected(state: store.state) {
                    store.send(.choiceOutcomeChecked(
                        sessionId: requestContext.sessionId,
                        messageId: messageId,
                        blockId: blockId,
                        result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
                    ))
                    return
                }
                let verdict = NaraQuestionDockPayload.evaluateChoiceReply(
                    in: detail.messages,
                    messageId: messageId,
                    payload: payload,
                    submittedText: existing.submittedText,
                    clientMessageId: existing.clientMessageId
                )
                switch verdict {
                case .settled:
                    store.send(.choiceOutcomeChecked(
                        sessionId: requestContext.sessionId,
                        messageId: messageId,
                        blockId: blockId,
                        result: .settled
                    ))
                    restoreComposerDraft(for: dockKey)
                case .open:
                    store.send(.choiceOutcomeChecked(
                        sessionId: requestContext.sessionId,
                        messageId: messageId,
                        blockId: blockId,
                        result: .open
                    ))
                case .missing:
                    store.send(.choiceOutcomeChecked(
                        sessionId: requestContext.sessionId,
                        messageId: messageId,
                        blockId: blockId,
                        result: .missing
                    ))
                }
            } catch {
                guard capturedEpoch == checkEpoch,
                      requestContext.matches(
                          currentGeneration: choiceCheckGenerations[dockKey] ?? 0,
                          currentSessionId: sessionId,
                          currentHostId: currentEffectiveHostId,
                          currentAuthContextKey: currentEffectiveAuthContextKey,
                          currentTargetId: nil,
                          isDisconnected: false,
                          requiresRepair: connectionStore?.state.requiresRepair == true
                      ) else { return }
                store.send(.choiceOutcomeChecked(
                    sessionId: requestContext.sessionId,
                    messageId: messageId,
                    blockId: blockId,
                    result: .error(SessionQuestionOutcomeCopy.checkFailedNotice)
                ))
            }
        }
    }

    private func activeRespondQuestion(state: ProjectSessionState) -> SessionUserQuestion? {
        guard state.sessionId == sessionId else { return nil }
        return state.userQuestions.last { item in
            guard item.status == .pending else { return false }
            if case .closed = state.questionPhases[item.requestId] { return false }
            if case .sent = state.questionPhases[item.requestId] { return false }
            return true
        }
    }

    private func activeA2UiQuestion(
        state: ProjectSessionState
    ) -> (messageId: String, payload: NaraQuestionDockPayload)? {
        guard state.sessionId == sessionId,
              !state.accessState.isUnavailable,
              let latestId = ProjectSessionState.latestChoiceMessageId(in: state.messages),
              !(state.submittedChoiceMessageIdsBySessionId[sessionId]?.contains(latestId) ?? false),
              let latest = state.messages.first(where: { $0.id == latestId }) else {
            return nil
        }
        for core in GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: latest.genuiBlocksJson, agentName: "어시스턴트") {
            guard core.canSubmitCard,
                  let surface = core.block.card,
                  let payload = NaraQuestionDockPayload.from(surface: surface, blockId: core.block.id) else {
                continue
            }
            return (messageId: latest.id, payload: payload)
        }
        return nil
    }

    private func questionCards(after messageId: String?, state: ProjectSessionState, isConnected: Bool) -> some View {
        let dockedId = activeRespondQuestion(state: state)?.requestId
        return ForEach(state.userQuestions.filter { $0.precedingMessageId == messageId && $0.requestId != dockedId }) { item in
            let respondArchived = state.session?.isArchived == true
            SessionQuestionCard(
                item: item,
                draft: state.questionDrafts[item.requestId] ?? SessionQuestionDraft(),
                phase: state.questionPhases[item.requestId],
                blockedReason: SessionQuestionCard.blockedReason(
                    sessionScope: sessionScope,
                    isConnected: isConnected,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isArchived: respondArchived
                ),
                isEditLocked: SessionQuestionCard.editLocked(
                    sessionScope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    isArchived: respondArchived
                ),
                dockState: questionDockBinding(for: .respond(requestId: item.requestId)),
                onCheckOutcome: { checkRespondQuestionOutcome(item: item) },
                send: { store.send($0) }
            )
            .hidesScrollToEndPill(id: "question-\(item.requestId)", while: state.acceptsQuestionInput(item))
        }
    }

    static func hasActiveDecisionCard(
        messages: [ProjectSessionMessage],
        submittedChoiceBlockIds: Set<String>
    ) -> Bool {
        guard let latestId = ProjectSessionState.latestChoiceMessageId(in: messages),
              let latest = messages.first(where: { $0.id == latestId }) else {
            return false
        }
        guard !submittedChoiceBlockIds.contains(latest.id) else { return false }
        return GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: latest.genuiBlocksJson, agentName: "어시스턴트").contains { core in
            core.isSelectable || core.canSubmitForm || core.canSubmitCard
        }
    }

    private static let subagentsEntryId = "subagents"
    private static let todoEntryId = "todo"

    struct DeckEntry: Identifiable, Equatable {
        let id: String
        let icon: String
        let title: String
        let detail: String?
    }

    static func turnStart(state: ProjectSessionState) -> Date? {
        state.turnStartedAt ?? (state.lastSentMessage?.role == .user ? state.lastSentMessage?.createdAt : nil)
    }

    static func currentSubagents(state: ProjectSessionState) -> [SessionObservedSubagent] {
        let observed = state.observedSubagents
        if let activeTurnId = state.activeTurnId, !activeTurnId.isEmpty {
            return observed.filter { $0.turnId == activeTurnId }
        }
        if let latestRunning = observed.last(where: { $0.status == .running }) {
            return observed.filter { $0.turnId == latestRunning.turnId }
        }
        guard !state.isTurnInFlight, let latest = observed.last else { return [] }
        return observed.filter { $0.turnId == latest.turnId }
    }

    static func deckEntries(state: ProjectSessionState, isTurnInFlight: Bool, now: Date = Date()) -> [DeckEntry] {
        var entries: [DeckEntry] = []
        let parentTurnActive = isTurnInFlight || state.isSending
        let subagents = currentSubagents(state: state)
        let runningSubagent = subagents.first { $0.isActivelyRunning(parentTurnActive: parentTurnActive) }
        let unconfirmedCount = subagents.count { $0.isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive) }
        let subagentLabel = subagents.isEmpty ? nil : "하위 작업 \(subagents.count)"
        if isTurnInFlight {
            let runDetail = [
                turnStart(state: state).map { DurationCopy.elapsed(seconds: now.timeIntervalSince($0)) },
                subagentLabel
            ].compactMap { $0 }.joined(separator: " · ")
            entries.append(
                DeckEntry(
                    id: "run",
                    icon: "sparkles",
                    title: state.liveProgressLabel?.isEmpty == false ? state.liveProgressLabel! : "답을 만들고 있어요",
                    detail: runDetail.isEmpty ? nil : runDetail
                )
            )
        }
        switch ActiveTodoPlanState(state.activeTodoPlan) {
        case .active(let plan):
            entries.append(
                DeckEntry(
                    id: todoEntryId,
                    icon: "checklist",
                    title: "할 일 \(plan.completedCount)/\(plan.totalCount)",
                    detail: plan.entries.first { $0.status != .completed }?.text
                )
            )
        case .cleared:
            break
        case .neverEmitted:
            if let latestTodo = state.reportedTodoLists.last, latestTodo.totalCount > 0 {
                entries.append(
                    DeckEntry(
                        id: todoEntryId,
                        icon: "checklist",
                        title: "할 일 \(latestTodo.completedCount)/\(latestTodo.totalCount)",
                        detail: latestTodo.todos.first { $0.status != .completed }?.text
                    )
                )
            }
        }
        if let subagentLabel {
            let detailText: String? = {
                if let runningSubagent {
                    return runningSubagent.description
                }
                if unconfirmedCount > 0 {
                    return "확인할 수 없음 \(unconfirmedCount)건"
                }
                return subagents.last?.description
            }()
            entries.append(
                DeckEntry(
                    id: subagentsEntryId,
                    icon: "person.2",
                    title: subagentLabel,
                    detail: detailText
                )
            )
        }
        return entries
    }

    @ViewBuilder
    private func cardDeckSection(
        state: ProjectSessionState,
        isTurnInFlight: Bool,
        disconnected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let hasPendingQuestion = state.userQuestions.contains(where: state.acceptsQuestionInput)
        if !hasPendingQuestion {
            if let pausedAt = linkPausedAt {
                cardDeck(
                    entries: Self.deckEntries(
                        state: state,
                        isTurnInFlight: isTurnInFlight,
                        now: pausedAt
                    ),
                    palette: palette,
                    canAct: false
                )
            } else if !disconnected {
                if isTurnInFlight {
                    TimelineView(.periodic(from: .now, by: 1.0)) { context in
                        cardDeck(
                            entries: Self.deckEntries(
                                state: state,
                                isTurnInFlight: true,
                                now: context.date
                            ),
                            palette: palette,
                            canAct: true
                        )
                    }
                } else {
                    cardDeck(entries: Self.deckEntries(state: state, isTurnInFlight: false), palette: palette, canAct: true)
                }
            }
        }
    }

    @ViewBuilder
    private func cardDeck(entries: [DeckEntry], palette: AgentFlowPalette, canAct: Bool = true) -> some View {
        if let head = entries.first {
            let extra = entries.count - 1
            let hasSubagents = entries.contains { $0.id == Self.subagentsEntryId }
            let headSheet = extra == 0 ? Self.deckSheet(for: head.id, hasSubagents: hasSubagents) : nil
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                if cardDeckExpanded && extra > 0 {
                    HStack {
                        Text("지금 \(entries.count)")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Button {
                            cardDeckExpanded = false
                        } label: {
                            Text("접기")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!canAct)
                        .accessibilityIdentifier("session-card-deck-collapse")
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    ForEach(entries) { entry in
                        let rowSheet = Self.deckSheet(for: entry.id, hasSubagents: hasSubagents)
                        NaraRow(
                            title: entry.title,
                            subtitle: entry.detail,
                            state: .normal,
                            action: canAct ? rowSheet.map { sheet in { openDetailSheet(sheet) } } : nil
                        ) {
                            Image(systemName: entry.icon)
                                .font(.system(size: AgentFlowComponentSize.iconMd))
                                .foregroundStyle(palette.fg2)
                        }
                        .accessibilityIdentifier("session-card-deck-\(entry.id)")
                    }
                } else {
                    Button {
                        if let headSheet {
                            openDetailSheet(headSheet)
                        } else {
                            cardDeckExpanded = true
                        }
                    } label: {
                        NaraRow(
                            title: head.title,
                            subtitle: head.detail,
                            trailingText: extra > 0 ? "외 \(extra)" : nil,
                            state: .normal
                        ) {
                            Image(systemName: head.icon)
                                .font(.system(size: AgentFlowComponentSize.iconMd))
                                .foregroundStyle(palette.fg2)
                        }
                    }
                    .buttonStyle(.plain)
                    .disabled(!canAct || (extra == 0 && headSheet == nil))
                    .accessibilityIdentifier("session-card-deck-summary")
                }
            }
            .background(shape.fill(palette.hov))
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("session-card-deck")
        }
    }

    private static func deckSheet(for entryId: String, hasSubagents: Bool) -> DetailSheet? {
        switch entryId {
        case subagentsEntryId: .subagents
        case "run": hasSubagents ? .subagents : nil
        case todoEntryId: .info
        default: nil
        }
    }

    static func matchedQueuedMessage(
        for message: ProjectSessionMessage,
        in queuedMessages: [QueuedSessionMessage]
    ) -> QueuedSessionMessage? {
        guard message.role == .user,
              message.turnState == .queued,
              let cleanTurnId = message.turnId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !cleanTurnId.isEmpty else {
            return nil
        }
        return queuedMessages.first { queued in
            queued.resolvedTurnId == cleanTurnId || queued.id == cleanTurnId
        }
    }

    static func visibleQueuedMessages(
        queuedMessages: [QueuedSessionMessage],
        messages: [ProjectSessionMessage]
    ) -> [QueuedSessionMessage] {
        let renderedQueuedTurnIds = Set(
            messages.compactMap { message -> String? in
                guard message.role == .user, message.turnState == .queued else { return nil }
                let clean = message.turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
                return (clean?.isEmpty == false) ? clean : nil
            }
        )
        guard !renderedQueuedTurnIds.isEmpty else { return queuedMessages }
        return queuedMessages.filter { queued in
            if let resolvedTurnId = queued.resolvedTurnId, renderedQueuedTurnIds.contains(resolvedTurnId) {
                return false
            }
            return !renderedQueuedTurnIds.contains(queued.id)
        }
    }

    @ViewBuilder
    private func queuedActionControls(
        messageId: String,
        isHeld: Bool,
        isSessionActive: Bool,
        canAct: Bool,
        showStatusLabel: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let block = QueuedMessageBlock.resolve(messageId, in: store.state.queuedMessages)
        if block == .parked {
            if showStatusLabel {
                queuedBlockLabel(block, palette: palette)
            }
        } else if !isReadonlyScope {
            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                HStack(spacing: AgentFlowSpace.u2) {
                    if showStatusLabel, block == .open {
                        Text(isHeld && isSessionActive ? "답이 끝나면 보내요" : "대기 중")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    if block == .open {
                        Button {
                            store.send(.sendQueuedMessageNow(messageId: messageId))
                        } label: {
                            Text("지금 보내기")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!canAct)
                        .accessibilityIdentifier("session-queue-send-now")
                        if isSessionActive {
                            Button {
                                store.send(.holdQueuedMessage(messageId: messageId))
                            } label: {
                                Text("끝난 뒤")
                                    .font(AgentFlowFont.xxs.weight(isHeld ? .semibold : .regular))
                                    .foregroundStyle(isHeld ? palette.fg : palette.fg2)
                                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(!canAct)
                            .accessibilityIdentifier("session-queue-hold")
                        }
                    }
                    Button {
                        store.send(.cancelQueuedMessage(messageId: messageId))
                    } label: {
                        Text("취소")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!canAct)
                    .accessibilityIdentifier("session-queue-cancel")
                }
                if block == .open {
                    Text(isSessionActive ? SessionQueueSheet.stopWarning : SessionQueueSheet.idleHint)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .accessibilityIdentifier(isSessionActive ? "session-queue-stop-warning" : "session-queue-idle-hint")
                } else if showStatusLabel {
                    queuedBlockLabel(block, palette: palette)
                }
            }
        } else if showStatusLabel {
            if block == .open {
                Text(isHeld && isSessionActive ? "답이 끝나면 보내요" : "대기 중")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            } else {
                queuedBlockLabel(block, palette: palette)
            }
        }
    }

    private func queuedBlockLabel(_ block: QueuedMessageBlock, palette: AgentFlowPalette) -> some View {
        Text(block.statusKo ?? "")
            .font(AgentFlowFont.xxxs)
            .foregroundStyle(palette.fg3)
            .multilineTextAlignment(.trailing)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("session-queue-blocked")
    }

    private func canActOnQueue(state: ProjectSessionState, session: ProjectSessionSummary?, disconnected: Bool) -> Bool {
        canCompose
            && !disconnected
            && !state.accessState.isUnavailable
            && session?.isArchived != true
            && state.queueActionMessageId == nil
    }

    nonisolated public static func composerPlaceholder(projectId: String?) -> String {
        guard let trimmed = projectId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return "이어서 시키기"
        }
        return "이어서 시키기"
    }

    #if canImport(UIKit)
    private func updateKeyboardVisibility(from notification: Notification) {
        let endFrame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
        lastKeyboardEndFrame = endFrame
        isKeyboardVisible = Self.keyboardIsVisible(
            endFrame: endFrame,
            window: hostWindowBox.window
        )
    }

    static func keyboardIsVisible(
        from notification: Notification,
        windowBounds: CGRect? = nil
    ) -> Bool {
        let endFrame = notification.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
        return keyboardIsVisible(endFrame: endFrame, windowBounds: windowBounds)
    }

    static func keyboardIsVisible(
        endFrame: CGRect?,
        windowBounds: CGRect? = nil,
        window: UIWindow? = nil
    ) -> Bool {
        guard let endFrame, endFrame.height > 0 else {
            return false
        }
        if let window {
            let localFrame = window.convert(endFrame, from: nil)
            let intersection = window.bounds.intersection(localFrame)
            return !intersection.isNull && intersection.height > 0
        }
        if let windowBounds {
            let intersection = windowBounds.intersection(endFrame)
            return !intersection.isNull && intersection.height > 0
        }
        let activeScene = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }
            .first { $0.activationState == .foregroundActive }
        guard let scene = activeScene else { return false }
        if let activeWindow = scene.windows.first(where: \.isKeyWindow) ?? scene.windows.first {
            let localFrame = activeWindow.convert(endFrame, from: nil)
            let intersection = activeWindow.bounds.intersection(localFrame)
            return !intersection.isNull && intersection.height > 0
        }
        let sceneBounds = scene.coordinateSpace.bounds
        let intersection = sceneBounds.intersection(endFrame)
        return !intersection.isNull && intersection.height > 0
    }
    #endif

    @MainActor
    static func liveActivityState(
        liveSurfaceModel: LiveSurfaceMirrorViewModel,
        state: ProjectSessionState,
        isDisconnected: Bool,
        isKeyboardVisible: Bool,
        isHiddenByDock: Bool
    ) -> NaraLiveActivityState {
        let subagents = currentSubagents(state: state)
        let parentTurnActive = state.isTurnInFlight || state.isSending
        let activeAgents = isDisconnected ? 0 : subagents.filter { $0.isActivelyRunning(parentTurnActive: parentTurnActive) }.count
        let deviceCount = (!isDisconnected && liveSurfaceModel.canDisplayChip) ? liveSurfaceModel.surfaces.count : 0
        return NaraLiveActivityState.resolve(
            deviceCount: deviceCount,
            activeDeviceName: liveSurfaceModel.activeDeviceName,
            deviceIconName: liveSurfaceModel.activeSurface?.kind.systemIconName ?? "iphone",
            deviceStatusDot: liveSurfaceModel.statusDot,
            activeAgentCount: activeAgents,
            totalAgentCount: subagents.count,
            isKeyboardVisible: isKeyboardVisible,
            isHiddenByDock: isHiddenByDock
        )
    }

    private func agentItems(for state: ProjectSessionState, now: Date) -> [NaraAgentItem] {
        let connectionAllowsControl = connectionStore.map {
            $0.state.activeProfile != nil && !$0.state.requiresRepair
        } ?? true
        let parentTurnActive = state.isTurnInFlight
            || state.isSending
            || (state.session == nil && cachedSession?.isActiveTurn == true)
        let providerId = (state.session ?? cachedSession)?.provider
        let providerName = providerId.map { ComposerModelFormatters.providerDisplayName($0, providers: providers) }
        return Self.currentSubagents(state: state).map { child in
            let title = [child.description, child.agentType].compactMap { $0 }.first { !$0.isEmpty } ?? "하위 작업"
            let effectivelyUnconfirmed = child.isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive)
            let status: NaraAgentStatus = {
                if effectivelyUnconfirmed {
                    return .unknown
                }
                if child.status == .running && child.waitingLabelKo != nil {
                    return .stopped
                }
                switch child.status {
                case .queued: return .queued
                case .running: return .running
                case .completed: return .completed
                case .stopped, .interrupted, .disconnected: return .stopped
                case .failed: return .failed
                case .unknown: return .unknown
                }
            }()
            let stopPhase = state.subagentStopPhases[child.id]
            let isStopping: Bool
            let stopStatusLabel: String?
            let stopNotice: String?
            switch stopPhase {
            case .stopping:
                isStopping = true
                stopStatusLabel = "멈춤 요청 중…"
                stopNotice = nil
            case .requested:
                isStopping = false
                stopStatusLabel = "멈춤 요청됨"
                stopNotice = nil
            case .unknown:
                isStopping = false
                stopStatusLabel = "전달 결과 불명"
                stopNotice = "자동 재시도하지 않습니다. 최신 상태를 확인해 주세요."
            case .notice(let text):
                isStopping = false
                stopStatusLabel = nil
                stopNotice = text
            case nil:
                isStopping = false
                stopStatusLabel = nil
                stopNotice = nil
            }
            let canStop = state.canStopSubagent(
                child,
                sessionScope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                connectionAllowsControl: connectionAllowsControl,
                parentTurnActive: parentTurnActive
            )
            let statsText = child.stats.map { stats in
                [
                    stats.totalTokens.map { "\($0.formatted()) 토큰" },
                    stats.toolUses.map { "도구 \($0)회" },
                    stats.durationMs.map { "\($0)ms" }
                ].compactMap { $0 }.joined(separator: " · ")
            }.flatMap { $0.isEmpty ? nil : $0 }
            let detail = [child.model, child.summary, statsText].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "\n")
            let statusLabel: String = {
                if effectivelyUnconfirmed {
                    return "확인할 수 없음"
                }
                if status == .running {
                    return "작업 중"
                }
                return child.effectiveStatusLabelKo(parentTurnActive: parentTurnActive)
            }()
            return NaraAgentItem(
                id: child.id,
                title: title,
                status: status,
                statusLabel: statusLabel,
                detail: detail.isEmpty ? nil : detail,
                providerId: providerId,
                providerName: providerName,
                elapsedLabel: child.elapsedSeconds(at: now).map { DurationCopy.elapsed(seconds: $0) },
                branchLabel: child.childThreadId,
                canStop: canStop,
                isStopping: isStopping,
                stopStatusLabel: stopStatusLabel,
                stopNotice: stopNotice,
                stopIdentifier: "session-subagent-stop-\(child.childThreadId)"
            )
        }
    }

    private func progressCard(state: ProjectSessionState, isSubagentSheet: Bool = false) -> some View {
        let connectionAllowsControl = connectionStore.map {
            $0.state.activeProfile != nil && !$0.state.requiresRepair
        } ?? true
        let parentTurnActive = state.isTurnInFlight
            || state.isSending
            || (state.session == nil && cachedSession?.isActiveTurn == true)
        return SessionProgressObservationCard(
            reportedTodoLists: isSubagentSheet ? [] : state.reportedTodoLists,
            activeTodoPlan: isSubagentSheet ? nil : state.activeTodoPlan,
            observedSubagents: isSubagentSheet ? Self.currentSubagents(state: state) : state.observedSubagents,
            isSubagentSheet: isSubagentSheet,
            parentTurnActive: parentTurnActive,
            subagentStopPhases: state.subagentStopPhases,
            canStopSubagent: { child in
                state.canStopSubagent(
                    child,
                    sessionScope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    connectionAllowsControl: connectionAllowsControl,
                    parentTurnActive: parentTurnActive
                )
            },
            onStopSubagent: { child in
                store.send(
                    .stopSubagent(
                        itemId: child.id,
                        sessionScope: sessionScope,
                        estopActive: estopActive,
                        hostMode: hostMode,
                        connectionAllowsControl: connectionAllowsControl
                    )
                )
            }
        )
    }

    @ViewBuilder
    private func detailSheetContent(_ sheet: DetailSheet) -> some View {
        let state = store.state
        switch sheet {
        case .queue:
            let queued = Self.visibleQueuedMessages(queuedMessages: state.queuedMessages, messages: state.messages)
            let isSessionActive = Self.isSessionActiveForQueue(
                state: state,
                session: state.session,
                cachedSession: cachedSession
            )
            SessionQueueSheet(
                messages: queued,
                blocks: Dictionary(
                    queued.map { ($0.id, QueuedMessageBlock.resolve($0.id, in: state.queuedMessages)) },
                    uniquingKeysWith: { first, _ in first }
                ),
                isSessionActive: isSessionActive,
                showsActions: !isReadonlyScope,
                canAct: canActOnQueue(
                    state: state,
                    session: state.session ?? cachedSession,
                    disconnected: isDisconnected(state: state)
                ),
                onSendNow: { store.send(.sendQueuedMessageNow(messageId: $0)) },
                onCancel: { store.send(.cancelQueuedMessage(messageId: $0)) },
                onClose: closeDetailSheet
            )
            .onChange(of: queued.isEmpty) { _, isEmpty in
                if isEmpty { closeDetailSheet() }
            }
        case .subagents:
            let connectionAllowsControl = connectionStore.map {
                $0.state.activeProfile != nil && !$0.state.requiresRepair
            } ?? true
            let parentTurnActive = state.isTurnInFlight
                || state.isSending
                || (state.session == nil && cachedSession?.isActiveTurn == true)
            let subagents = Self.currentSubagents(state: state)
            let hasStoppable = subagents.contains { child in
                state.canStopSubagent(
                    child,
                    sessionScope: sessionScope,
                    estopActive: estopActive,
                    hostMode: hostMode,
                    connectionAllowsControl: connectionAllowsControl,
                    parentTurnActive: parentTurnActive
                )
            }
            TimelineView(.periodic(from: .now, by: 1)) { context in
                let items = agentItems(for: state, now: linkPausedAt ?? context.date)
                NaraAgentsSheet(
                    items: items,
                    initialSelectedItemId: selectedSubagentItemId,
                    onClose: closeDetailSheet,
                    onStop: hasStoppable ? { item in
                        store.send(
                            .stopSubagent(
                                itemId: item.id,
                                sessionScope: sessionScope,
                                estopActive: estopActive,
                                hostMode: hostMode,
                                connectionAllowsControl: connectionAllowsControl
                            )
                        )
                    } : nil
                ) {
                    if let note = ProviderStreamNotes.subagent(
                        providers.entry((state.session ?? cachedSession)?.provider)?.liveSubagentStream
                    ) {
                        NaraNote(message: note, tone: .neutral)
                            .accessibilityIdentifier("subagent-sheet-stream-unsupported")
                    }
                }
                .id(sessionId)
            }
            .presentationDetents([.medium, .large])
        case .info:
            sessionInfoSheet(state: state)
        }
    }

    private func sessionInfoSheet(state: ProjectSessionState) -> some View {
        NavigationStack {
            sessionInfoView(state: state, isPushed: false)
        }
        .presentationDetents([.medium, .large])
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.hidden)
    }

    @ViewBuilder
    private func sessionInfoView(state: ProjectSessionState, isPushed: Bool) -> some View {
        let session = state.session ?? cachedSession
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let canMutateWorkItems = SessionWorkItemsPolicy.canMutate(
            scope: sessionScope,
            estopActive: estopActive,
            hostMode: hostMode,
            isConnected: hostId != nil && !workItemsIsExpired
        ) && session?.isArchived != true
        let diffTotals = threadOverviewModel.diffTotals
        let githubCount = threadOverviewModel.githubLinks.linkedCount
        let supportsSessionSchedules = projectsStore?.state.serverCapabilities.supportsSessionSchedules == true
        let supportsSessionAgents = projectsStore?.state.serverCapabilities.supportsSessionAgents == true
        let canDisplaySessionAgents = threadOverviewModel.agentsViewModel.canDisplay(
            supportsSessionAgents: supportsSessionAgents
        )
        let threadOverviewOffline = isDisconnected(state: state)
        let agentsTrailing = threadOverviewModel.agentsViewModel.trailingSummaryKo(
            supportsSessionAgents: supportsSessionAgents,
            isOffline: threadOverviewOffline
        )
        let hasFailedAgents = threadOverviewModel.agentsViewModel.hasFailedAgents(
            supportsSessionAgents: supportsSessionAgents
        )
        let bodyContent = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SessionInfoSummary(
                session: session,
                permission: ComposerPermissionDisplay.resolve(
                    autonomy: session?.autonomy,
                    scope: sessionScope,
                    blockedReason: usageSource?.mutationDisabledReason
                )
            )
            if let loadError = threadOverviewModel.loadError {
                NaraNote(
                    message: "요약 정보를 불러오지 못했어요",
                    reason: loadError,
                    tone: .failed,
                    actionTitle: "다시 시도",
                    actionIdentifier: "session-thread-overview-retry-button",
                    onAction: { threadOverviewRefreshNonce &+= 1 }
                )
                .accessibilityIdentifier("session-thread-overview-load-error")
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                if supportsSessionSchedules {
                    NaraRow(
                        title: "스레드 자동화",
                        trailingText: threadOverviewModel.schedulesLoadError != nil
                            ? "불러오기 실패"
                            : threadOverviewModel.schedules.trailingSummaryKo,
                        state: threadOverviewModel.schedulesLoadError != nil ? .failed : .normal,
                        action: { activeThreadOverviewSheet = .schedules }
                    ) {
                        Image(systemName: "calendar.badge.clock")
                            .foregroundStyle(palette.fg2)
                            .accessibilityHidden(true)
                    }
                    .accessibilityIdentifier("session-thread-schedules-row")
                }

                if canDisplaySessionAgents {
                    NaraRow(
                        title: "작업 중인 에이전트",
                        trailingText: agentsTrailing,
                        state: hasFailedAgents ? .failed : .normal,
                        action: { activeThreadOverviewSheet = .agents }
                    ) {
                        Image(systemName: "person.2")
                            .foregroundStyle(palette.fg2)
                            .accessibilityHidden(true)
                    }
                    .accessibilityIdentifier("session-thread-agents-row")
                }

                NaraRow(
                    title: "결과",
                    trailingText: OverviewSummary.artifactsTrailing(count: threadOverviewModel.artifacts.count),
                    action: { activeThreadOverviewSheet = .artifacts }
                ) {
                    Image(systemName: "doc")
                        .foregroundStyle(palette.fg2)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("session-thread-artifacts-row")

                NaraRow(
                    title: "변경 파일",
                    trailingText: OverviewSummary.diffTrailing(additions: diffTotals.additions, deletions: diffTotals.deletions),
                    action: { activeThreadOverviewSheet = .diff }
                ) {
                    Image(systemName: "arrow.left.arrow.right")
                        .foregroundStyle(palette.fg2)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("session-thread-diff-row")

                NaraRow(
                    title: "이슈 · PR",
                    trailingText: OverviewSummary.githubTrailing(count: githubCount),
                    action: { activeThreadOverviewSheet = .github }
                ) {
                    Image(systemName: "link")
                        .foregroundStyle(palette.fg2)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("session-thread-github-row")

                NaraRow(
                    title: "백그라운드 작업",
                    trailingText: state.completionChecks.last.map { CompletionCheckPresentation($0).title }
                        ?? (session?.isActiveTurn == true ? "응답 진행 중" : "없음"),
                    action: { activeThreadOverviewSheet = .background }
                ) {
                    Image(systemName: "waveform.path.ecg")
                        .foregroundStyle(palette.fg2)
                        .accessibilityHidden(true)
                }
                .accessibilityIdentifier("session-thread-background-row")

                if let connectionStore {
                    NaraRow(
                        title: "다른 기기에서 이어보기",
                        trailingText: connectionStore.state.profiles.count > 1 ? "\(connectionStore.state.profiles.count)대" : nil,
                        action: { activeThreadOverviewSheet = .continuity }
                    ) {
                        Image(systemName: "iphone.and.arrow.forward")
                            .foregroundStyle(palette.fg2)
                            .accessibilityHidden(true)
                    }
                    .accessibilityIdentifier("session-thread-continuity-row")
                }
            }
            if workItemsRepository != nil || workItemsIsExpired {
                SessionWorkItemsSectionView(
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: workItemsAuthContextKey,
                    sheetScopeKey: workItemsSheetScopeKey,
                    isExpired: workItemsIsExpired,
                    canMutate: canMutateWorkItems,
                    refreshTrigger: workItemsRefreshToken,
                    repository: workItemsRepository,
                    streamNote: ProviderStreamNotes.todo(providers.entry(session?.provider)?.liveTodoStream),
                    viewModel: workItemsViewModel,
                    onOpenDestination: { destination in
                        activeWorkItemsDestination = destination
                    }
                )
            }
            if state.activeTodoPlan != nil || !state.reportedTodoLists.isEmpty || !state.observedSubagents.isEmpty {
                progressCard(state: state)
            }
        }
        .padding(.top, AgentFlowSpace.u2)

        Group {
            if isPushed {
                ScrollView {
                    bodyContent
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u4)
                }
                .screenBackground(palette)
                .navigationTitle("스레드")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
            } else {
                NaraSheet(title: "스레드", onClose: closeDetailSheet) {
                    bodyContent
                }
                #if os(iOS)
                .toolbar(.hidden, for: .navigationBar)
                #endif
            }
        }
        .task(id: "\(workItemsRefreshToken)|\(state.realtimeOverviewRevision)") {
            guard workItemsRefreshToken > 0 || state.realtimeOverviewRevision > 0 else { return }
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            threadOverviewRealtimeNonce &+= 1
        }
        .onChange(of: supportsSessionAgents) { _, available in
            threadOverviewModel.agentsViewModel.syncCapability(available: available)
            if !available && activeThreadOverviewSheet == .agents {
                activeThreadOverviewSheet = nil
            }
        }
        .onChange(of: threadOverviewOffline) { _, offline in
            if offline {
                threadOverviewModel.agentsViewModel.markOffline()
            }
        }
        .task(id: "info-agents-rt-\(hostId ?? "")-\(sessionId)-\(connectionStore?.state.pairedGeneration ?? 0)-\(canDisplaySessionAgents ? 1 : 0)-\(scenePhase == .active)-\(connectionStore?.state.requiresRepair == true ? 1 : 0)") {
            guard scenePhase == .active,
                  connectionStore?.state.requiresRepair != true,
                  let realtimeClient,
                  canDisplaySessionAgents else {
                return
            }
            for await event in realtimeClient.streamSessionAgentsEvents(sessionId: sessionId) {
                if Task.isCancelled { break }
                await threadOverviewModel.agentsViewModel.handleRealtimeEvent(
                    event,
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: currentEffectiveAuthContextKey,
                    isAvailableNow: { projectsStore?.state.serverCapabilities.supportsSessionAgents == true },
                    isOffline: isDisconnected(state: store.state),
                    workspace: connectionStore?.state.workspace,
                    onUnauthorized: { connectionStore?.send(.sessionUnauthorized) },
                    onCapabilityUnavailable: {
                        if activeThreadOverviewSheet == .agents {
                            activeThreadOverviewSheet = nil
                        }
                    }
                )
            }
        }
        .task(id: "\(hostId ?? "")|\(sessionId)|\(supportsSessionSchedules ? 1 : 0)|\(supportsSessionAgents ? 1 : 0)|\(session?.status ?? "")|\(session?.isArchived == true ? 1 : 0)|\(threadOverviewRealtimeNonce)|\(threadOverviewRefreshNonce)") {
            await threadOverviewModel.refresh(
                sessionId: sessionId,
                projectId: sessionProjectId,
                hostId: hostId,
                authContextKey: currentEffectiveAuthContextKey ?? "",
                scope: sessionScope,
                workspace: connectionStore?.state.workspace,
                liveSurfaceCapabilities: projectsStore.map {
                    OverviewPanelModel.reportedLiveSurfaceCapabilities($0.state.serverCapabilities.liveSurface)
                } ?? nil,
                schedulesSupported: supportsSessionSchedules,
                supportsSessionAgents: { projectsStore?.state.serverCapabilities.supportsSessionAgents == true },
                isOffline: isDisconnected(state: store.state),
                onAgentsUnauthorized: { connectionStore?.send(.sessionUnauthorized) },
                onAgentsCapabilityUnavailable: {
                    if activeThreadOverviewSheet == .agents {
                        activeThreadOverviewSheet = nil
                    }
                }
            )
        }
        .sheet(item: $activeThreadOverviewSheet) { destination in
            switch destination {
            case .schedules:
                OverviewSchedulesSheet(
                    snapshot: threadOverviewModel.schedules,
                    loadError: threadOverviewModel.schedulesLoadError,
                    workspace: connectionStore?.state.workspace,
                    canMutate: (connectionStore?.state.canEditWorkspace == true) && !estopActive,
                    onReload: {
                        await threadOverviewModel.reloadSchedules(
                            sessionId: sessionId,
                            hostId: hostId,
                            workspace: connectionStore?.state.workspace,
                            isSupported: supportsSessionSchedules
                        )
                    },
                    onClose: { activeThreadOverviewSheet = nil }
                )
            case .agents:
                if canDisplaySessionAgents {
                    let liveState = store.state
                    let currentSession = liveState.session ?? cachedSession
                    let connectionAllowsControl = connectionStore.map {
                        $0.state.activeProfile != nil && !$0.state.requiresRepair && $0.state.canEditWorkspace
                    } ?? (sessionScope == .standard)
                    let canControlAgents = connectionAllowsControl
                        && !estopActive
                        && (hostMode == nil || hostMode == .normal)
                        && !isDisconnected(state: liveState)
                        && currentSession?.isArchived != true
                    let parentTurnActive = liveState.isTurnInFlight
                        || liveState.isSending
                        || (liveState.session == nil && cachedSession?.isActiveTurn == true)
                    OverviewAgentsSheet(
                        agentsModel: threadOverviewModel.agentsViewModel,
                        isAvailableNow: { projectsStore?.state.serverCapabilities.supportsSessionAgents == true },
                        isOffline: isDisconnected(state: liveState),
                        sessionId: sessionId,
                        hostId: hostId,
                        authContextKey: currentEffectiveAuthContextKey,
                        workspace: connectionStore?.state.workspace,
                        canMutate: canControlAgents,
                        resolveStoppableControlItemId: canControlAgents ? { agent in
                            OverviewAgentsSheet.resolveStoppableControlItemId(
                                for: agent,
                                activeSessionId: sessionId,
                                sessionState: liveState,
                                fallbackProvider: currentSession?.provider,
                                providers: providers,
                                sessionScope: sessionScope,
                                estopActive: estopActive,
                                hostMode: hostMode,
                                connectionAllowsControl: connectionAllowsControl,
                                parentTurnActive: parentTurnActive
                            )
                        } : nil,
                        onStopSubagentItemId: canControlAgents ? { controlItemId in
                            store.send(
                                .stopSubagent(
                                    itemId: controlItemId,
                                    sessionScope: sessionScope,
                                    estopActive: estopActive,
                                    hostMode: hostMode,
                                    connectionAllowsControl: connectionAllowsControl
                                )
                            )
                        } : nil,
                        onSendInstruction: (canControlAgents && projectRepository != nil) ? { agent, text in
                            guard let targetId = agent.target?.targetSessionId, !targetId.isEmpty,
                                  let projectRepository else {
                                throw DomainError.invalidInput("지시를 전달할 대상 세션을 찾지 못했어요.")
                            }
                            _ = try await projectRepository.sendSessionMessage(
                                sessionId: targetId,
                                text: text,
                                model: nil
                            )
                        } : nil,
                        onUnauthorized: { connectionStore?.send(.sessionUnauthorized) },
                        onCapabilityUnavailable: { activeThreadOverviewSheet = nil },
                        onSelectTarget: { target in
                            guard target.isNavigable else { return }
                            activeThreadOverviewSheet = nil
                            handleAgentTarget(target)
                        },
                        onClose: { activeThreadOverviewSheet = nil }
                    )
                } else {
                    EmptyView()
                }
            case .artifacts:
                OverviewArtifactsSheet(
                    artifacts: threadOverviewModel.artifacts,
                    fetchContent: connectionStore?.state.workspace.map { workspace in
                        { artifact in
                            try await workspace.fetchSessionArtifactContent(
                                artifactId: artifact.id,
                                mediaType: artifact.mediaType,
                                expectedSizeBytes: artifact.sizeBytes
                            )
                        }
                    },
                    onClose: { activeThreadOverviewSheet = nil }
                )
            case .diff:
                OverviewDiffSheet(
                    files: threadOverviewModel.diffFiles,
                    projectId: sessionProjectId,
                    onOpenProjectDiff: onOpenProjectDiff.map { handler in
                        { targetProjectId in
                            activeThreadOverviewSheet = nil
                            showsPushedInfo = false
                            closeDetailSheet()
                            handler(targetProjectId)
                        }
                    },
                    onClose: { activeThreadOverviewSheet = nil }
                )
            case .github:
                OverviewGitHubLinksSheet(
                    links: threadOverviewModel.githubLinks,
                    projectId: sessionProjectId,
                    onOpenProjectDiff: onOpenProjectDiff.map { handler in
                        { targetProjectId in
                            activeThreadOverviewSheet = nil
                            showsPushedInfo = false
                            closeDetailSheet()
                            handler(targetProjectId)
                        }
                    },
                    onClose: { activeThreadOverviewSheet = nil }
                )
            case .background:
                OverviewBackgroundSheet(
                    isSessionActive: session?.isActiveTurn == true,
                    completionChecks: state.completionChecks,
                    onClose: { activeThreadOverviewSheet = nil }
                )
            case .continuity:
                if let connectionStore {
                    OverviewContinuitySheet(
                        connection: connectionStore,
                        onOpenHostSwitcher: onOpenHostSwitcher.map { handler in
                            {
                                activeThreadOverviewSheet = nil
                                showsPushedInfo = false
                                closeDetailSheet()
                                Task { @MainActor in
                                    await Task.yield()
                                    handler()
                                }
                            }
                        },
                        onClose: { activeThreadOverviewSheet = nil }
                    )
                }
            default:
                EmptyView()
            }
        }
        .navigationDestination(item: $activeWorkItemsDestination) { destination in
            SessionWorkItemsDestinationView(
                destination: destination,
                viewModel: workItemsViewModel,
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: workItemsAuthContextKey,
                isExpired: workItemsIsExpired,
                canMutate: canMutateWorkItems,
                repository: workItemsRepository,
                showsCancelButton: false,
                onClose: { activeWorkItemsDestination = nil }
            )
        }
    }

    private func cancelFailoverHandoff() {
        store.send(.clearFailoverNotice)
        if store.state.selectedModel != nil {
            store.send(.selectModel(nil))
        }
    }

    @ViewBuilder
    private func queuedMessagesSection(
        state: ProjectSessionState,
        session: ProjectSessionSummary?,
        disconnected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let visibleQueued = Self.visibleQueuedMessages(
            queuedMessages: state.queuedMessages,
            messages: state.messages
        )
        if let latest = visibleQueued.last {
            let isHeld = state.heldQueuedMessageIds.contains(latest.id)
            let isSessionActive = Self.isSessionActiveForQueue(
                state: state,
                session: session,
                cachedSession: cachedSession
            )
            let canAct = canActOnQueue(state: state, session: session, disconnected: disconnected)
            let bubbleShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            VStack(alignment: .trailing, spacing: AgentFlowSpace.u1_5) {
                if visibleQueued.count > 1 {
                    Button {
                        openDetailSheet(.queue)
                    } label: {
                        Text("기다리는 말 \(visibleQueued.count - 1)")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .padding(.horizontal, AgentFlowSpace.u2_5)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .background(Capsule(style: .continuous).fill(palette.hov))
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("session-queue-earlier-toggle")
                }
                VStack(alignment: .trailing, spacing: AgentFlowSpace.u1_5) {
                    Text(verbatim: latest.text.isEmpty ? "대기 중인 말" : latest.text)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                        .padding(.horizontal, AgentFlowSpace.u3_5)
                        .padding(.vertical, AgentFlowSpace.u2)
                        .background(bubbleShape.fill(palette.hov))
                    queuedActionControls(
                        messageId: latest.id,
                        isHeld: isHeld,
                        isSessionActive: isSessionActive,
                        canAct: canAct,
                        showStatusLabel: true,
                        palette: palette
                    )
                }
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("session-queued-message-bubble")
        }
    }

    @ViewBuilder
    private func messageCard(
        _ message: ProjectSessionMessage,
        palette: AgentFlowPalette,
        canChoose: Bool,
        isDisconnected: Bool,
        isSessionActive: Bool = false,
        onRestoreUnsent: ((String) -> Void)? = nil,
        matchedQueuedMessage: QueuedSessionMessage? = nil,
        isQueuedHeld: Bool = false,
        canActOnQueued: Bool = false,
        htmlScope: SessionHtmlArtifactScope? = nil,
        activeTurnId: String? = nil
    ) -> some View {
        if message.role == .user {
            let isQueued = message.turnState == .queued
            let isCancelled = message.turnState == .cancelled
            let isMuted = isQueued || isCancelled
            HStack {
                Spacer(minLength: AgentFlowSpace.u7)
                VStack(alignment: .trailing, spacing: AgentFlowSpace.u1) {
                    if let origin = message.sideChatDelivery {
                        Label(origin.displayLabelKo, systemImage: "arrow.branch")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u2)
                            .padding(.vertical, AgentFlowSpace.u0_5)
                            .background(Capsule().fill(palette.s2))
                            .accessibilityIdentifier("session-msg-side-chat-origin-\(message.id)")
                    }
                    Text(message.content)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(isMuted ? palette.fg2 : palette.userBubbleFg)
                        .textSelection(.enabled)
                        .padding(.horizontal, AgentFlowSpace.u3_5)
                        .padding(.vertical, AgentFlowSpace.u2_5)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                .fill(isMuted ? palette.s1 : palette.userBubbleBg)
                        )
                    if let copyText = NaraMessageActionPolicy.userCopyText(
                        rawText: message.rawText,
                        hasAttachments: message.hasAttachments,
                        content: message.content
                    ) {
                        NaraSentMessageCopyButton(text: copyText) { outcome in
                            messageToast.show(outcome)
                        }
                    }
                    if let caption = matchedQueuedMessage.flatMap({
                        QueuedMessageBlock.resolve($0.id, in: store.state.queuedMessages).statusKo
                    }) ?? Self.turnStateCaption(for: message, isSessionActive: isSessionActive) {
                        Text(caption)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .multilineTextAlignment(.trailing)
                            .accessibilityIdentifier(
                                isQueued ? "session-msg-queued-caption" : "session-msg-cancelled-caption"
                            )
                    }
                    if isQueued, let matchedQueuedMessage {
                        queuedActionControls(
                            messageId: matchedQueuedMessage.id,
                            isHeld: isQueuedHeld,
                            isSessionActive: isSessionActive,
                            canAct: canActOnQueued,
                            showStatusLabel: false,
                            palette: palette
                        )
                    }
                    if isCancelled,
                       let onRestoreUnsent,
                       let restoreText = message.restorableUnsentText {
                        Button("입력창에 넣기") {
                            onRestoreUnsent(restoreText)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .accessibilityIdentifier("session-msg-restore-button")
                    }
                }
            }
        } else if message.isError {
            NaraNote(message: "실행 오류", reason: message.content, tone: .failed)
        } else if message.isNotice {
            if message.noticeCode?.caseInsensitiveCompare(ContextHandoffContract.noticeCode) == .orderedSame,
               let handoff = message.contextHandoff ?? resolvedLatestContextHandoff(session: store.state.session ?? cachedSession),
               handoff.hasChain {
                NaraModelHandoffView(
                    chain: handoff.toModelHandoffChain(providers: providers)
                )
                .accessibilityIdentifier("session-notice-\(message.id)")
            } else if message.noticeCode?.caseInsensitiveCompare("inline_media_omitted") == .orderedSame {
                NaraNote(
                    message: message.content,
                    tone: .warning
                )
                .accessibilityIdentifier("session-notice-inline-media-omitted")
            } else {
                let tone: NaraNoteTone = switch message.noticeLevel {
                case "error": .failed
                case "warning": .warning
                default: .neutral
                }
                NaraNote(
                    message: message.content,
                    tone: tone
                )
                .accessibilityIdentifier("session-notice-\(message.id)")
            }
        } else {
            let coreBlocks = GenUiActivityMapper.blocks(fromCoreGenuiBlocksJson: message.genuiBlocksJson, agentName: "어시스턴트")
            let partitioned = NaraInlineReportParser.partition(coreBlocks)
            let segments = MarkdownBlockParser.splitting(message.content, replacingA2UiFences: Set(partitioned.others.map(\.fenceIndex)))
            let currentSessionForActions = store.state.session ?? cachedSession
            let writableForActions = canCompose && !isDisconnected && currentSessionForActions?.isArchived != true
            let canOpenSideChatForActions = Self.canOpenSideChat(
                writable: writableForActions,
                hasProjectRepository: projectRepository != nil,
                session: currentSessionForActions,
                capabilities: projectsStore?.state.serverCapabilities,
                providers: providers
            )
            let isKeyboardMenuOpen = Binding<Bool>(
                get: { keyboardAnswerMenuMessageId == message.id },
                set: { if !$0 && keyboardAnswerMenuMessageId == message.id { keyboardAnswerMenuMessageId = nil } }
            )
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text("어")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.tileFg)
                        .frame(width: AgentFlowComponentSize.avatarSm, height: AgentFlowComponentSize.avatarSm)
                        .background(Circle().fill(palette.tileBg))
                        .accessibilityHidden(true)
                    Text("어시스턴트")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    if let deliveryStatus = message.sideChatDeliveryStatus {
                        Text(deliveryStatus.labelKo)
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u1_5)
                            .padding(.vertical, AgentFlowSpace.u0_5)
                            .background(Capsule().fill(palette.s2))
                            .accessibilityIdentifier("session-msg-delivery-status-\(message.id)")
                    }
                    Spacer(minLength: 0)
                }
                if !partitioned.reports.isEmpty {
                    NaraInlineReportGroupView(blocks: partitioned.reports.map(\.block))
                }
                ForEach(Array(segments.enumerated()), id: \.offset) { _, segment in
                    switch segment {
                    case .text(let text):
                        NaraSelectableAnswerText(
                            text,
                            font: AgentFlowFont.body,
                            color: palette.fg,
                            lineSpacing: AgentFlowSpace.u1,
                            onQuoteSelection: writableForActions ? { phrase in
                                insertSelectedQuote(phrase)
                            } : nil,
                            onSideChatSelection: canOpenSideChatForActions ? { phrase in
                                openSideChat(turnId: message.turnId, quote: phrase)
                            } : nil,
                            onSelectionChanged: { selected in
                                if let selected {
                                    activeSelectionByMessageId[message.id] = selected
                                } else {
                                    activeSelectionByMessageId.removeValue(forKey: message.id)
                                }
                            }
                        )
                    case .fence(let fenceIndex):
                        if let core = partitioned.others.first(where: { $0.fenceIndex == fenceIndex }) {
                            coreBlockView(core, messageId: message.id, canChoose: canChoose)
                                .padding(.vertical, AgentFlowLayout.decisionCardGap - AgentFlowSpace.u1_5)
                        }
                    }
                }
                if !isDisconnected,
                   store.state.sessionId == sessionId,
                   let htmlScope,
                   htmlScope.canLoad,
                   let workspace = connectionStore?.state.workspace {
                    let htmlArtifacts = SessionHtmlArtifactPolicy.attributedArtifacts(
                        for: message,
                        in: htmlArtifactsModel.groupedByItem,
                        sessionId: sessionId,
                        activeTurnId: activeTurnId
                    )
                    if !htmlArtifacts.isEmpty {
                        SessionHtmlArtifactCardsView(
                            artifacts: htmlArtifacts,
                            sessionId: sessionId,
                            threadId: message.threadId,
                            itemId: message.id,
                            scope: htmlScope,
                            model: htmlArtifactsModel,
                            workspace: workspace
                        )
                    }
                }
                let currentSession = store.state.session ?? cachedSession
                let trimmedReply = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
                let parentId = currentSession?.sideChatParentSessionId
                let parentLookupKnown = !(projectsStore?.state.projects ?? []).isEmpty
                let parentSession = parentId.flatMap { id in
                    projectsStore?.state.projects.flatMap(\.sessions).first { $0.id == id }
                }
                if !trimmedReply.isEmpty,
                   let onInsertIntoParentMainChat,
                   let parentId,
                   SideChatComposerInsertPolicy.canInsertIntoMainChat(
                       isSideChat: currentSession?.isSideChat == true,
                       parentSessionId: parentId,
                       parentSession: parentSession,
                       parentLookupKnown: parentLookupKnown,
                       hasInsertHandler: true,
                       canCompose: canCompose,
                       isDisconnected: isDisconnected,
                       isArchived: currentSession?.isArchived == true
                   ) {
                    Button {
                        onInsertIntoParentMainChat(parentId, trimmedReply)
                    } label: {
                        Label("본 대화에 넣기", systemImage: "arrow.uturn.left")
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .accessibilityIdentifier("session-side-chat-insert-main-\(message.id)")
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .contextMenu {
                answerMenuItems(message: message, isDisconnected: isDisconnected)
            }
            .accessibilityActions {
                answerMenuItems(message: message, isDisconnected: isDisconnected)
            }
            .naraKeyboardAnswerMenu(cornerRadius: AgentFlowRadius.md) {
                keyboardAnswerMenuMessageId = message.id
            }
            .confirmationDialog(
                "답변 메뉴",
                isPresented: isKeyboardMenuOpen,
                titleVisibility: .hidden
            ) {
                answerMenuItems(message: message, isDisconnected: isDisconnected)
            }
            .accessibilityIdentifier("session-assistant-message-\(message.id)")
        }
    }

    @ViewBuilder
    private func activityCardsSection(_ cards: [SessionActivityCard], palette: AgentFlowPalette) -> some View {
        DisclosureGroup {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                ForEach(cards) { card in
                    SessionActivityCardView(card: card)
                }
            }
            .padding(.top, AgentFlowSpace.u1_5)
        } label: {
            Label("명령 · 파일 · 도구 기록 \(cards.count)개", systemImage: "terminal")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
        }
        .padding(AgentFlowSpace.u3)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.hov)
        )
        .accessibilityIdentifier("session-activity-cards-section")
    }

    @ViewBuilder
    private func coreBlockView(_ core: CoreGenUiBlock, messageId: String, canChoose: Bool) -> some View {
        if activeRespondQuestion(state: store.state) == nil,
           let docked = activeA2UiQuestion(state: store.state),
           docked.messageId == messageId,
           docked.payload.id == core.block.id {
            EmptyView()
        } else {
            let inlineKey = NaraQuestionDockKey.a2ui(messageId: messageId, blockId: core.block.id)
            let storageKey = SessionChoiceOutcome.storageKey(messageId: messageId, blockId: core.block.id)
            let sessionOutcomes = store.state.choiceOutcomesBySessionId[sessionId] ?? [:]
            let inlineOutcome = sessionOutcomes[storageKey]
            let isInlineUncertain = sessionOutcomes.values.contains { $0.messageId == messageId && $0.isUncertain }
            let isChoiceInFlight = store.state.pendingChoiceBySendToken.values.contains {
                $0.sessionId == sessionId && $0.messageId == messageId
            }
            let isSubmitted = store.state.submittedChoiceMessageIdsBySessionId[sessionId]?.contains(messageId) ?? false
            let active = canChoose && !isSubmitted && !isInlineUncertain && !isChoiceInFlight
            let enabled = active && (core.isSelectable || core.canSubmitForm || core.canSubmitCard)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                GenUiFrameView(
                    block: core.block,
                    isSubmitted: !enabled,
                    onSubmitForReview: { values in
                        guard active, let text = core.formMessage(values: values) else { return }
                        submitA2UiChoice(text: text, messageId: messageId, blockId: core.block.id, dockKey: inlineKey)
                    },
                    onSelectChoice: core.isSelectable && active ? { optionId in
                        guard let option = core.selectableOption(id: optionId) else { return }
                        submitA2UiChoice(text: option.title, messageId: messageId, blockId: core.block.id, dockKey: inlineKey)
                    } : nil,
                    onCardReply: core.canSubmitCard && active ? { text in
                        submitA2UiChoice(text: text, messageId: messageId, blockId: core.block.id, dockKey: inlineKey)
                    } : nil,
                    sessionInput: !core.block.isSubmitted
                )
                .id(messageId + ":" + core.block.id)
                .hidesScrollToEndPill(id: "decision-\(messageId)-\(core.block.id)", while: enabled)
                if let inlineOutcome, !inlineOutcome.message.isEmpty {
                    let inlinePayload = core.block.card.flatMap {
                        NaraQuestionDockPayload.from(surface: $0, blockId: core.block.id)
                    }
                    NaraNote(
                        message: inlineOutcome.message,
                        tone: inlineOutcome.isFailure ? .failed : .neutral,
                        actionTitle: inlineOutcome.isUncertain
                            ? (inlineOutcome.checkState == .checking
                                ? SessionQuestionOutcomeCopy.checkingAction
                                : SessionQuestionOutcomeCopy.checkAction)
                            : nil,
                        actionIdentifier: inlineOutcome.isUncertain ? "session-question-check" : nil,
                        onAction: inlineOutcome.isUncertain && inlineOutcome.checkState != .checking
                            ? {
                                checkA2UiChoiceOutcome(
                                    dockKey: inlineKey,
                                    messageId: messageId,
                                    blockId: core.block.id,
                                    payload: inlinePayload
                                )
                            }
                            : nil
                    )
                    .accessibilityIdentifier("nara-inline-choice-notice")
                }
            }
        }
    }

    @ViewBuilder
    private func answerMenuItems(
        message: ProjectSessionMessage,
        isDisconnected: Bool
    ) -> some View {
        let session = store.state.session ?? cachedSession
        let writable = canCompose && !isDisconnected && session?.isArchived != true
        let canOpenSideChat = Self.canOpenSideChat(
            writable: writable,
            hasProjectRepository: projectRepository != nil,
            session: session,
            capabilities: projectsStore?.state.serverCapabilities,
            providers: providers
        )
        let canTellPm = writable
            && projectRepository != nil
            && sessionProjectId?.isEmpty == false
            && session?.isSideChat != true
            && !isForwardingToPm
        let trimmedAnswer = message.content.trimmingCharacters(in: .whitespacesAndNewlines)
        let activeSelection = activeSelectionByMessageId[message.id]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let phraseOrFull = (activeSelection?.isEmpty == false) ? (activeSelection ?? trimmedAnswer) : trimmedAnswer
        if writable || canOpenSideChat || canTellPm {
            Section("이어서 하기") {
                if writable {
                    Button("이 답변으로 이어 묻기") {
                        insertSelectedQuote(phraseOrFull)
                    }
                    .disabled(phraseOrFull.isEmpty)
                }
                if canOpenSideChat {
                    Button("사이드 채팅에서 질문") {
                        openSideChat(turnId: message.turnId, quote: phraseOrFull)
                    }
                } else if session?.isSideChat != true,
                          projectsStore?.state.serverCapabilities.supportsSideChat == true,
                          let reason = Self.sideChatReadOnlyBlockReason(session: session, providers: providers) {
                    Button("사이드 채팅에서 질문 · \(reason)") {}
                        .disabled(true)
                }
                if let resolvedProjectId = sessionProjectId, canTellPm {
                    Button("PM에 전달") {
                        forwardAnswerToPm(projectId: resolvedProjectId, answer: trimmedAnswer)
                    }
                    .disabled(trimmedAnswer.isEmpty)
                }
            }
        }
        Section("복사하기") {
            Button("선택 영역 복사") {
                if let activeSelection, !activeSelection.isEmpty {
                    copyAndToast(activeSelection)
                }
            }
            .disabled(activeSelection?.isEmpty != false)
            Button("답변 복사") {
                copyAndToast(message.content)
            }
            .disabled(trimmedAnswer.isEmpty)
            Button("대화 전체 · Markdown") {
                copyAndToast(sessionTranscriptMarkdown())
            }
            Button("답변 JSON 복사") {
                copyAndToast(sessionMessageJSON(message))
            }
            Button("세션 ID 복사") {
                copyAndToast(sessionId)
            }
        }
    }

    private func sideChatSheet(target: SideChatTarget, palette: AgentFlowPalette) -> some View {
        let trimmed = sideChatQuestionDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let session = store.state.session ?? cachedSession
        let disconnected = isDisconnected(state: store.state)
        let writable = canCompose && !disconnected && session?.isArchived != true
        let capabilities = projectsStore?.state.serverCapabilities
        let sideChatAllowed = Self.canOpenSideChat(
            writable: writable,
            hasProjectRepository: projectRepository != nil,
            session: session,
            capabilities: capabilities,
            providers: providers
        )
        let isCompact = NaraMessageActionPolicy.isCompactHeight(sessionViewportHeight)
        let unavailableMessage = sideChatAllowed
            ? nil
            : Self.sideChatUnavailableReason(
                writable: writable,
                hasProjectRepository: projectRepository != nil,
                session: session,
                capabilities: capabilities,
                providers: providers
            )
        let canSubmit = !trimmed.isEmpty && !isCreatingSideChat && sideChatAllowed
        return NavigationStack {
            VStack(spacing: 0) {
                ScrollView(.vertical) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        if let banner = Self.sideChatBanner(unavailableMessage: unavailableMessage, sideChatError: sideChatError) {
                            if let identifier = banner.identifier {
                                RefusalNoticeBanner(title: banner.title, detail: banner.detail)
                                    .accessibilityIdentifier(identifier)
                            } else {
                                RefusalNoticeBanner(title: banner.title, detail: banner.detail)
                            }
                        }
                        if let quote = target.quote {
                            NaraSideChatQuoteBox(quote: quote, isCompact: isCompact)
                        }
                        Text("원본 대화 흐름은 그대로 두고 곁에서 따로 질문해요.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(AgentFlowSpace.u4)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .scrollDismissesKeyboard(.interactively)
                HStack(alignment: .bottom, spacing: AgentFlowSpace.u2) {
                    TextField(
                        target.quote == nil ? "궁금한 내용을 입력해 주세요" : "선택한 구절에 대해 질문하기",
                        text: SafeTextInput.binding($sideChatQuestionDraft, isLocked: isCreatingSideChat),
                        axis: .vertical
                    )
                    .lineLimit(isCompact ? 1...3 : 2...6)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .focused($sideChatFieldFocused)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.vertical, AgentFlowSpace.u2_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                            .fill(palette.s2)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                    )
                    .safeTextInputLocked(isCreatingSideChat, isFocused: sideChatFieldFocused) {
                        sideChatFieldFocused = false
                    }
                    .onChange(of: sideChatQuestionDraft) { _, updated in
                        let key = currentEffectiveSessionId
                        guard !key.isEmpty else { return }
                        if updated.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                            sideChatDraftsBySessionId.removeValue(forKey: key)
                        } else {
                            sideChatDraftsBySessionId[key] = updated
                        }
                    }
                    .accessibilityIdentifier("session-side-chat-field")
                    Button {
                        guard !trimmed.isEmpty, !isCreatingSideChat else { return }
                        let liveSession = store.state.session ?? cachedSession
                        let liveDisconnected = isDisconnected(state: store.state)
                        let liveWritable = canCompose && !liveDisconnected && liveSession?.isArchived != true
                        let liveCapabilities = projectsStore?.state.serverCapabilities
                        guard Self.canOpenSideChat(
                            writable: liveWritable,
                            hasProjectRepository: projectRepository != nil,
                            session: liveSession,
                            capabilities: liveCapabilities,
                            providers: providers
                        ), let projectRepository else {
                            sideChatError = Self.sideChatUnavailableReason(
                                writable: liveWritable,
                                hasProjectRepository: projectRepository != nil,
                                session: liveSession,
                                capabilities: liveCapabilities,
                                providers: providers
                            )
                            return
                        }
                        let payloadQuestion = NaraMessageActionPolicy.combineSideChatQuestion(
                            quote: target.quote,
                            question: trimmed
                        )
                        sideChatRequestGeneration &+= 1
                        let requestContext = SideActionRequestContext(
                            generation: sideChatRequestGeneration,
                            sessionId: currentEffectiveSessionId,
                            hostId: currentEffectiveHostId,
                            authContextKey: currentEffectiveAuthContextKey,
                            targetId: target.id
                        )
                        isCreatingSideChat = true
                        sideChatError = nil
                        Task {
                            defer {
                                if sideChatRequestGeneration == requestContext.generation {
                                    isCreatingSideChat = false
                                }
                            }
                            do {
                                let created = try await projectRepository.createSideChat(
                                    sessionId: requestContext.sessionId,
                                    turnId: target.turnId,
                                    question: payloadQuestion
                                )
                                guard requestContext.matches(
                                    currentGeneration: sideChatRequestGeneration,
                                    currentSessionId: currentEffectiveSessionId,
                                    currentHostId: currentEffectiveHostId,
                                    currentAuthContextKey: currentEffectiveAuthContextKey,
                                    currentTargetId: sideChatTarget?.id,
                                    isDisconnected: isDisconnected(state: store.state),
                                    requiresRepair: connectionStore?.state.requiresRepair == true
                                ) else { return }
                                sideChatDraftsBySessionId.removeValue(forKey: requestContext.sessionId)
                                sideChatTarget = nil
                                sideChatQuestionDraft = ""
                                sheetCoordinator?.dismissSheet(id: Self.sideChatSheetId)
                                onOpenSideChat?(created)
                            } catch {
                                guard requestContext.matches(
                                    currentGeneration: sideChatRequestGeneration,
                                    currentSessionId: currentEffectiveSessionId,
                                    currentHostId: currentEffectiveHostId,
                                    currentAuthContextKey: currentEffectiveAuthContextKey,
                                    currentTargetId: sideChatTarget?.id,
                                    isDisconnected: isDisconnected(state: store.state),
                                    requiresRepair: connectionStore?.state.requiresRepair == true
                                ) else { return }
                                sideChatError = UserFacingCopy.errorMessageKo(error)
                            }
                        }
                    } label: {
                        Group {
                            if isCreatingSideChat {
                                ProgressView()
                                    .controlSize(.small)
                                    .tint(canSubmit ? palette.actionInk : palette.fg3)
                            } else {
                                Image(systemName: "arrow.up")
                                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                                    .foregroundStyle(canSubmit ? palette.actionInk : palette.fg3)
                            }
                        }
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .background(Circle().fill(canSubmit ? palette.action : palette.s3))
                        .frame(width: AgentFlowLayout.controlMinHeight, height: AgentFlowLayout.controlMinHeight)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .disabled(!canSubmit)
                    .accessibilityLabel(isCreatingSideChat ? "만드는 중…" : "보내기")
                    .accessibilityIdentifier("session-side-chat-submit")
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, isCompact ? AgentFlowSpace.u2 : AgentFlowSpace.u3)
                .background(palette.s1)
            }
            .screenBackground(palette)
            .navigationTitle("사이드 채팅")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { closeSideChatSheet() }
                }
            }
            .onKeyPress(.escape) {
                if !NaraMessageActionPolicy.shouldDismissSideChat(
                    activeAlertPresent: sheetCoordinator?.activeAlert != nil,
                    topOverlayId: sheetCoordinator?.topOverlayId,
                    sideChatSheetId: Self.sideChatSheetId
                ) {
                    return .ignored
                }
                closeSideChatSheet()
                return .handled
            }
            .onAppear {
                sideChatFieldFocused = true
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func forwardAnswerToPm(projectId: String, answer: String) {
        guard !answer.isEmpty, !isForwardingToPm, let projectRepository else { return }
        let title = (store.state.session ?? cachedSession)?.title ?? initialTitle
        let body = "대화에서 전달한 답변이에요.\n\n출처: \(title) (\(sessionId))\n\n\(quoteAnswer(answer, into: ""))"
        pmForwardGeneration &+= 1
        let requestContext = SideActionRequestContext(
            generation: pmForwardGeneration,
            sessionId: currentEffectiveSessionId,
            hostId: currentEffectiveHostId,
            authContextKey: currentEffectiveAuthContextKey
        )
        isForwardingToPm = true
        answerActionError = nil
        answerActionNotice = nil
        Task {
            defer {
                if pmForwardGeneration == requestContext.generation {
                    isForwardingToPm = false
                }
            }
            do {
                _ = try await projectRepository.sendProjectPmMessage(projectId: projectId, text: body)
                guard requestContext.matches(
                    currentGeneration: pmForwardGeneration,
                    currentSessionId: currentEffectiveSessionId,
                    currentHostId: currentEffectiveHostId,
                    currentAuthContextKey: currentEffectiveAuthContextKey,
                    isDisconnected: isDisconnected(state: store.state),
                    requiresRepair: connectionStore?.state.requiresRepair == true
                ) else { return }
                answerActionNotice = "PM 대화에 전달했어요."
            } catch {
                guard requestContext.matches(
                    currentGeneration: pmForwardGeneration,
                    currentSessionId: currentEffectiveSessionId,
                    currentHostId: currentEffectiveHostId,
                    currentAuthContextKey: currentEffectiveAuthContextKey,
                    isDisconnected: isDisconnected(state: store.state),
                    requiresRepair: connectionStore?.state.requiresRepair == true
                ) else { return }
                answerActionError = UserFacingCopy.errorMessageKo(error)
            }
        }
    }

    private func quoteAnswer(_ answer: String, into draft: String) -> String {
        let kept = answer.count > 2_000 ? String(answer.prefix(2_000)) + "…" : answer
        let quoted = kept.split(separator: "\n", omittingEmptySubsequences: false)
            .map { "> \($0)" }
            .joined(separator: "\n")
        return draft.isEmpty ? "\(quoted)\n\n" : "\(quoted)\n\n\(draft)"
    }

    private func sessionTranscriptMarkdown() -> String {
        store.state.messages.map { item in
            let speaker: String = {
                if item.role == .user { return "나" }
                if item.isError { return "오류" }
                if item.isNotice { return "안내" }
                return "어시스턴트"
            }()
            return "### \(speaker)\n\n\(item.content)"
        }.joined(separator: "\n\n")
    }

    private func sessionMessageJSON(_ message: ProjectSessionMessage) -> String {
        var payload: [String: Any] = [
            "sessionId": sessionId,
            "messageId": message.id,
            "role": message.role.rawValue,
            "content": message.content
        ]
        if let turnId = message.turnId {
            payload["turnId"] = turnId
        }
        guard let data = try? JSONSerialization.data(withJSONObject: payload, options: [.prettyPrinted, .sortedKeys]),
              let text = String(data: data, encoding: .utf8) else {
            return message.content
        }
        return text
    }

    private func copyAndToast(_ value: String) {
        let outcome = NaraClipboard.copy(value)
        messageToast.show(outcome)
        answerActionNotice = nil
        answerActionError = nil
    }

    private func evaluateContextHandoffEligibility(
        session: ProjectSessionSummary?,
        isTurnInFlight: Bool,
        disconnected: Bool
    ) -> ContextHandoffEligibility {
        let effectiveScope = connectionStore?.state.activeProfile?.scope ?? sessionScope
        let hasWorkspace = connectionStore?.state.workspace != nil
        let isConnected = !disconnected && hasWorkspace && (connectionStore?.state.activeProfile != nil || hostId != nil)
        return SessionContextHandoffPolicy.evaluate(
            sessionsHandoffAvailable: projectsStore?.state.serverCapabilities.supportsSessionHandoff == true,
            isConnected: isConnected,
            requiresRepair: connectionStore?.state.requiresRepair == true,
            scope: effectiveScope,
            estopActive: estopActive,
            hostMode: hostMode,
            session: session,
            projectArchived: false,
            isSessionDeleted: store.state.isDeleted,
            isAccessUnavailable: store.state.accessState.isUnavailable,
            isPmPastAttemptReadOnly: isWorkTaskReadOnlyBlocked,
            isTurnInFlight: isTurnInFlight || store.state.isSending,
            isInFlight: store.state.isContextHandoffInFlight
        )
    }

    private func handleComposerModelSelection(
        _ nextModel: ComposerModel?,
        session: ProjectSessionSummary?,
        isTurnInFlight: Bool,
        disconnected: Bool
    ) {
        guard let nextModel, !nextModel.isDefaultReset else {
            contextHandoffFailure = nil
            contextHandoffBlockedNotice = nil
            store.send(.selectModel(nextModel))
            return
        }
        guard let session,
              let currentProvider = session.provider?.trimmingCharacters(in: .whitespacesAndNewlines),
              !currentProvider.isEmpty else {
            contextHandoffFailure = nil
            contextHandoffBlockedNotice = nil
            store.send(.selectModel(nextModel))
            return
        }
        let targetProvider = nextModel.provider.trimmingCharacters(in: .whitespacesAndNewlines)
        let sameProvider = currentProvider.caseInsensitiveCompare(targetProvider) == .orderedSame
        let multiAccountAvailable = projectsStore?.state.serverCapabilities.supportsMultiAccountLogin == true
        let activeProviderAccounts = accountDirectory.activeRegisteredAccountCount(for: targetProvider)
        let accountResolution = SessionContextHandoffPolicy.resolveAccountPatch(
            targetRawAccountId: nextModel.accountId,
            currentAccountId: session.accountId,
            sameProvider: sameProvider,
            multiAccountLoginAvailable: multiAccountAvailable,
            activeRegisteredAccountCountForTargetProvider: activeProviderAccounts
        )
        let accountPatch: ContextHandoffAccountPatch
        switch accountResolution {
        case .patch(let resolvedPatch):
            accountPatch = resolvedPatch
        case .hostDefaultRevertUnavailable:
            contextHandoffFailure = nil
            contextHandoffBlockedNotice = ContextHandoffErrorCopy.hostDefaultRevertUnavailableKo
            return
        }
        let isNoChange = SessionContextHandoffPolicy.isNoChange(
            targetProvider: targetProvider,
            targetModel: nextModel.model,
            accountPatch: accountPatch,
            session: session
        )
        if isNoChange {
            contextHandoffFailure = nil
            contextHandoffBlockedNotice = nil
            let effortChanged = nextModel.effort != session.effort || nextModel.clearEffort
            let tierChanged = nextModel.serviceTier != session.serviceTier || nextModel.clearServiceTier
            if effortChanged || tierChanged {
                store.send(.selectModel(nextModel))
            }
            return
        }
        let currentNormalizedAccount = SessionContextHandoffPolicy.normalizeAccountId(session.accountId)
        let accountChanged: Bool = switch accountPatch {
        case .omit:
            false
        case .explicitNull:
            currentNormalizedAccount != nil
        case .account(let targetAccount):
            currentNormalizedAccount != targetAccount
        }
        if projectsStore?.state.serverCapabilities.supportsSessionHandoff != true {
            if !sameProvider || accountChanged {
                let eligibility = evaluateContextHandoffEligibility(
                    session: session,
                    isTurnInFlight: isTurnInFlight,
                    disconnected: disconnected
                )
                contextHandoffFailure = nil
                contextHandoffBlockedNotice = eligibility.blockedReasonKo
                return
            }
            contextHandoffFailure = nil
            contextHandoffBlockedNotice = nil
            store.send(.selectModel(nextModel))
            return
        }
        let eligibility = evaluateContextHandoffEligibility(
            session: session,
            isTurnInFlight: isTurnInFlight,
            disconnected: disconnected
        )
        guard eligibility.allowed else {
            contextHandoffBlockedNotice = eligibility.blockedReasonKo
            return
        }
        let targetLabel = nextModel.label.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            ? (nextModel.model.isEmpty ? providers.name(for: targetProvider) : nextModel.model)
            : nextModel.label
        let request = ContextHandoffRequest(
            provider: targetProvider,
            model: nextModel.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : nextModel.model,
            accountPatch: accountPatch,
            effort: nextModel.clearEffort ? nil : nextModel.effort,
            note: nil
        )
        performContextHandoff(request: request, targetLabel: targetLabel, retryModel: nextModel)
    }

    private func retryContextHandoff() {
        guard let failure = contextHandoffFailure else { return }
        let liveSession = store.state.session ?? cachedSession
        let liveDisconnected = isDisconnected(state: store.state)
        let liveTurnInFlight = store.state.isTurnInFlight
            || (store.state.session == nil && cachedSession?.isActiveTurn == true)
        let eligibility = evaluateContextHandoffEligibility(
            session: liveSession,
            isTurnInFlight: liveTurnInFlight,
            disconnected: liveDisconnected
        )
        guard eligibility.allowed else {
            contextHandoffFailure = ContextHandoffFailureState(
                targetLabel: failure.targetLabel,
                detail: eligibility.blockedReasonKo ?? failure.detail,
                request: failure.request,
                retryModel: failure.retryModel
            )
            return
        }
        performContextHandoff(
            request: failure.request,
            targetLabel: failure.targetLabel,
            retryModel: failure.retryModel
        )
    }

    private func performContextHandoff(
        request: ContextHandoffRequest,
        targetLabel: String,
        retryModel: ComposerModel?
    ) {
        guard !store.state.isContextHandoffInFlight,
              let workspace = connectionStore?.state.workspace else {
            return
        }
        contextHandoffGeneration &+= 1
        let guardToken = ContextHandoffGuardToken(
            sessionId: currentEffectiveSessionId,
            hostId: currentEffectiveHostId,
            connectionGeneration: connectionStore?.state.connectionGeneration ?? 0,
            authContextKey: currentEffectiveAuthContextKey,
            handoffGeneration: contextHandoffGeneration
        )
        store.send(.setContextHandoffInFlight(true))
        contextHandoffFailure = nil
        contextHandoffBlockedNotice = nil
        Task {
            do {
                let result = try await workspace.performSessionContextHandoff(
                    sessionId: guardToken.sessionId,
                    request: request
                )
                guard !Task.isCancelled,
                      guardToken.matches(
                          sessionId: currentEffectiveSessionId,
                          hostId: currentEffectiveHostId,
                          connectionGeneration: connectionStore?.state.connectionGeneration ?? 0,
                          authContextKey: currentEffectiveAuthContextKey,
                          handoffGeneration: contextHandoffGeneration
                      ) else {
                    return
                }
                if let existing = latestContextHandoff, existing.seqIndex > result.contextHandoff.seqIndex {
                    latestContextHandoff = existing
                } else {
                    latestContextHandoff = result.contextHandoff
                }
                contextHandoffFailure = nil
                contextHandoffBlockedNotice = nil
                store.send(
                    .contextHandoffSucceeded(
                        session: result.session,
                        contextHandoff: result.contextHandoff,
                        noticeItem: result.noticeMessage
                    )
                )
                store.send(.forceRefresh)
            } catch {
                guard !Task.isCancelled,
                      guardToken.matches(
                          sessionId: currentEffectiveSessionId,
                          hostId: currentEffectiveHostId,
                          connectionGeneration: connectionStore?.state.connectionGeneration ?? 0,
                          authContextKey: currentEffectiveAuthContextKey,
                          handoffGeneration: contextHandoffGeneration
                      ) else {
                    return
                }
                store.send(.setContextHandoffInFlight(false))
                let isUnauthorized: Bool = {
                    if case DomainError.unauthorized = error { return true }
                    if case let DomainError.serverRefused(rawCode, _) = error {
                        let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                        return code == "unauthorized" || code == "sign_in_required" || code == "token_revoked"
                    }
                    return false
                }()
                if isUnauthorized {
                    connectionStore?.send(.sessionUnauthorized)
                }
                contextHandoffFailure = ContextHandoffFailureState(
                    targetLabel: targetLabel,
                    detail: ContextHandoffErrorCopy.messageKo(error),
                    request: request,
                    retryModel: retryModel
                )
            }
        }
    }

    @ViewBuilder
    private func composerBar(
        state: ProjectSessionState,
        disconnected: Bool,
        palette: AgentFlowPalette,
        activeDockPayload: NaraQuestionDockPayload? = nil,
        activeDockKey: NaraQuestionDockKey? = nil
    ) -> some View {
        let disconnected = isDisconnected(state: state)
        let trimmed = state.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasSelectedQuote = composerQuotesBySessionId[currentEffectiveSessionId]?
            .trimmingCharacters(in: .whitespacesAndNewlines)
            .isEmpty == false
        let isComposerSending = state.isSending || state.isContextHandoffInFlight || isVerifyingQuotes || isCreatingSideChat
        let canSend = canCompose && !disconnected && !state.accessState.isUnavailable && !state.isSendBusy && !state.isContextHandoffInFlight && !isCreatingSideChat && (!trimmed.isEmpty || !state.attachments.isEmpty || hasSelectedQuote)

        if !canCompose {
            let session = state.session ?? cachedSession
            let notice: String = {
                if state.isDeleted {
                    return "다른 기기에서 삭제된 대화라 메시지를 보낼 수 없어요."
                }
                if isWorkTaskSession && pmWorkTasksModel.isPastAttempt {
                    return "이전 시도의 대화예요. 읽기만 할 수 있어요."
                }
                if isWorkTaskSession && (pmWorkTasksModel.isMismatchedOwner || pmWorkTasksModel.isScopeDenied) {
                    return "이 프로젝트의 PM 작업 목록과 맞지 않아 메시지를 보낼 수 없어요."
                }
                if isWorkTaskSession && pmWorkTasksModel.isUnlinkedWorkSession {
                    return "현재 담당 대화와 연결되지 않은 작업 세션이에요. 읽기만 할 수 있어요."
                }
                if isWorkTaskSession && pmWorkTasksModel.isFeatureDisabled {
                    return "작업 세션 기능이 꺼져 있어 메시지를 보낼 수 없어요."
                }
                if isWorkTaskSession && (pmWorkTasksModel.loadError != nil || pmWorkTasksModel.detailError != nil) {
                    return "작업 상태를 확인하지 못해 메시지를 잠갔어요. 다시 불러온 뒤 보내 주세요."
                }
                if isWorkTaskSession && (pmWorkTasksModel.isWorkSessionWriteLocked || !pmWorkTasksModel.matchesActiveWorkTaskSession(sessionId)) {
                    return "작업 상태를 확인하는 중이에요. 확인이 끝나면 입력할 수 있어요."
                }
                if estopActive {
                    return "전체 정지 중에는 메시지를 보낼 수 없습니다."
                }
                if hostMode == .quarantine || hostMode == .adopting {
                    return "호스트 점검 중에는 메시지를 보낼 수 없습니다."
                }
                if connectionStore?.state.requiresRepair == true {
                    return "연결이 만료됐어요. 다시 연결해 주세요."
                }
                if session?.isArchived == true {
                    return "보관한 대화에는 메시지를 보낼 수 없습니다. 보관을 해제한 뒤 이어서 말씀해 주세요."
                }
                return "보기 전용으로 연결된 기기에서는 메시지를 보낼 수 없습니다."
            }()
            VStack(spacing: 0) {
                if let hostResourcesStore {
                    HostResourcesComposerCardSlot(
                        store: hostResourcesStore,
                        currentProjectId: sessionProjectId
                    )
                    .padding(.bottom, AgentFlowSpace.u1_5)
                }
                Text(notice)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.top, AgentFlowSpace.u3)
                if !state.composerText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text(state.composerText)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u3)
                } else {
                    Spacer().frame(height: AgentFlowSpace.u3)
                }
            }
            .background(palette.s2, ignoresSafeAreaEdges: .bottom)
        } else {
            let session = state.session ?? cachedSession
            let isTurnInFlight = state.isTurnInFlight
                || (state.session == nil && cachedSession?.isActiveTurn == true)
            VStack(spacing: AgentFlowSpace.u1) {
                if let hostResourcesStore {
                    HostResourcesComposerCardSlot(
                        store: hostResourcesStore,
                        currentProjectId: sessionProjectId
                    )
                }
                if let attachedMaterial = state.attachedMaterial {
                    AttachedMaterialBar(
                        material: attachedMaterial,
                        refusal: state.materialSendRefusal,
                        onRefreshMaterial: openMaterialPicker,
                        onSwitchTarget: nil,
                        onUnlink: { store.send(.clearAttachedMaterial) }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                if let activeQuote = composerQuotesBySessionId[currentEffectiveSessionId],
                   !activeQuote.isEmpty {
                    NaraComposerQuoteChip(
                        quote: activeQuote,
                        isCompact: NaraMessageActionPolicy.isCompactHeight(sessionViewportHeight),
                        onRemove: {
                            composerQuotesBySessionId.removeValue(forKey: currentEffectiveSessionId)
                            composerFocused = true
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                if !state.attachedQuotes.isEmpty || state.recallSendRefusal != nil {
                    AttachedQuotesBannerView(
                        quotes: state.attachedQuotes,
                        refusal: state.recallSendRefusal,
                        isVerifying: isVerifyingQuotes,
                        onRemoveQuote: { sid, iid in
                            store.send(.removeQuote(sessionId: sid, itemId: iid))
                        },
                        onDismissRefusal: {
                            store.send(.dismissRecallRefusal)
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }
                let canOpenRecallSearch = projectsStore != nil
                    && connectionStore != nil
                    && (recallClient != nil || connectionStore?.state.workspace != nil)
                let hasPendingDecisionCard = Self.hasActiveDecisionCard(
                    messages: state.messages,
                    submittedChoiceBlockIds: state.submittedChoiceMessageIdsBySessionId[sessionId] ?? []
                )
                let effectiveFollowupsSettings = followupsSettings ?? loadedFollowupsSettings ?? FollowupsSettings(enabled: false, sendOnClick: false)
                let followupConfig: ComposerFollowupSuggestionConfig? = state.visibleFollowupSuggestion(
                    settings: effectiveFollowupsSettings,
                    canCompose: canCompose && !disconnected,
                    hasPendingApproval: hasPendingApproval,
                    hasPendingDecisionCard: hasPendingDecisionCard || hasProposedSwarmBatch
                ).map { visible in
                    ComposerFollowupSuggestionConfig(
                        suggestion: visible.suggestion,
                        index: visible.index,
                        total: visible.total,
                        sendOnClick: effectiveFollowupsSettings.sendOnClick,
                        busy: state.isSendBusy || isVerifyingQuotes,
                        onCycle: { delta in store.send(.cycleFollowupSuggestion(delta: delta)) },
                        onApply: { forceInsertOnly in
                            store.send(.updateComposer(visible.suggestion.prompt))
                            if forceInsertOnly || !effectiveFollowupsSettings.sendOnClick {
                                composerFocused = true
                            } else {
                                store.send(.sendMessage)
                            }
                        },
                        onDismiss: { store.send(.dismissFollowupSuggestion) }
                    )
                }
                if let compactionPhase = Self.mappedCompactionPhase(
                    for: state,
                    isTurnInFlight: isTurnInFlight,
                    disconnected: disconnected
                ) {
                    let canRetryCompact = !disconnected
                        && canCompose
                        && !isReadonlyScope
                        && !isTurnInFlight
                        && !state.isSendBusy
                        && session?.isArchived != true
                    NaraCompactionStatusBar(
                        phase: compactionPhase,
                        canRetry: canRetryCompact,
                        retryBlockedReason: disconnected
                            ? "연결이 끊겨 지금은 다시 시도할 수 없어요."
                            : (isReadonlyScope ? "보기 전용 연결에서는 다시 시도할 수 없어요." : nil),
                        onRetry: {
                            store.send(.retryCompaction)
                        }
                    )
                }
                if let questionFollowUpNotice, activeDockPayload != nil {
                    Text(questionFollowUpNotice)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.needs)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .accessibilityIdentifier("project-composer-followup-notice")
                }
                if let failure = contextHandoffFailure {
                    NaraModelHandoffView(
                        chain: ModelHandoffChain(
                            steps: [],
                            failedTarget: failure.targetLabel,
                            detailText: failure.detail
                        ),
                        onCancel: {
                            contextHandoffFailure = nil
                        },
                        onRetry: {
                            retryContextHandoff()
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                } else if let blockedNotice = contextHandoffBlockedNotice, !blockedNotice.isEmpty {
                    NaraNote(
                        message: blockedNotice,
                        tone: .neutral
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .accessibilityIdentifier("session-context-handoff-blocked-note")
                }
                if disconnected {
                    Text("글은 남겨 두고, 이어지면 보낼 수 있어요")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .accessibilityIdentifier("project-composer-disconnected-hint")
                }
                UnifiedChatComposer(
                    text: Binding(
                        get: { state.composerText },
                        set: {
                            if questionFollowUpNotice != nil {
                                questionFollowUpNotice = nil
                            }
                            store.send(.updateComposer($0))
                        }
                    ),
                    voiceContext: [sessionId, state.sessionId, projectId, hostId],
                    placeholder: Self.composerPlaceholder(projectId: sessionProjectId),
                    compactPlaceholder: "메시지 입력",
                    isSending: isComposerSending,
                    canSend: canSend && !isVerifyingQuotes,
                    isSessionArchived: session?.isArchived == true,
                    isDisconnected: disconnected,
                    isRunning: isTurnInFlight,
                    isStopping: state.isInterrupting,
                    onStop: (canCompose && !disconnected && !state.accessState.isUnavailable && !state.isInterrupting) ? {
                        requestStopConfirmation(isTurnInFlight: isTurnInFlight)
                    } : nil,
                    isFocused: $composerFocused,
                    directoryTarget: .session(sessionId),
                    projectSkillTrust: projectSkillTrust,
                    quickActions: ComposerMaterialAccess.quickActions(for: materialAccess, canCompose: canCompose && !state.accessState.isUnavailable),
                    onQuickAction: { _ in openMaterialPicker?() },
                    onRecallQuote: canOpenRecallSearch ? { openRecallSearch() } : nil,
                    attachments: Binding(
                        get: { store.state.attachments },
                        set: { store.send(.updateAttachments($0)) }
                    ),
                    onAttachmentError: { store.send(.reportAttachmentError($0)) },
                    roomTools: liveSurfaceTools(disconnected: disconnected),
                    modelConfig: modelRepository.map { repo in
                        UnifiedComposerModelConfig(
                            repository: repo,
                            target: .session(sessionId),
                            currentProvider: session?.provider,
                            currentAccountId: session?.accountId,
                            currentHostLoginInUse: session?.hostLoginInUse == true && session?.accountId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty != false,
                            currentModel: session?.model,
                            currentServiceTier: session?.serviceTier,
                            autonomy: session?.autonomy,
                            selection: Binding(
                                get: { store.state.selectedModel },
                                set: { nextModel in
                                    handleComposerModelSelection(
                                        nextModel,
                                        session: session,
                                        isTurnInFlight: isTurnInFlight,
                                        disconnected: disconnected
                                    )
                                }
                            ),
                            isDisabled: isComposerSending || state.isContextHandoffInFlight
                        )
                    },
                    followupSuggestion: followupConfig,
                    textFieldIdentifier: "project-composer-field",
                    sendButtonIdentifier: "project-composer-send",
                    compactionPhase: state.sessionId == sessionId ? state.compactionStatusBySessionId[sessionId]?.phase : nil,
                    onCompactNow: { scope in
                        let liveState = store.state
                        let liveProfile = connectionStore?.state.activeProfile ?? usageSource?.profile
                        guard let liveProfile,
                              scope == ComposerUsageScope(profile: liveProfile, sessionID: sessionId),
                              !scope.sessionID.isEmpty,
                              scope.sessionID == sessionId,
                              scope.sessionID == liveState.sessionId,
                              !scope.sessionID.hasPrefix("bot:"),
                              !scope.sessionID.hasPrefix("room:"),
                              !isDisconnected(state: liveState),
                              canCompose,
                              !isReadonlyScope,
                              !liveState.isDeleted,
                              !liveState.accessState.isUnavailable,
                              liveState.session?.isArchived != true,
                              !liveState.isTurnInFlight,
                              !liveState.isSendBusy else {
                            return false
                        }
                        if case .busy = liveState.compactionStatusBySessionId[scope.sessionID]?.phase {
                            return false
                        }
                        let beforeToken = liveState.nextSendToken
                        store.send(.compactNow(sessionId: scope.sessionID))
                        return store.state.nextSendToken > beforeToken
                            && store.state.activeSendToken == store.state.nextSendToken
                    },
                    onSubmit: {
                        guard canSend, !isVerifyingQuotes else { return }
                        composerFocused = false
                        if let activeDockPayload {
                            let trimmedFollowUp = state.composerText.trimmingCharacters(in: .whitespacesAndNewlines)
                            guard !trimmedFollowUp.isEmpty else {
                                questionFollowUpNotice = "추가 질문을 입력해 주세요."
                                return
                            }
                            guard state.attachments.isEmpty else {
                                questionFollowUpNotice = "추가 질문에는 첨부 파일을 붙일 수 없어요. 첨부를 빼고 다시 보내 주세요."
                                return
                            }
                            let hasSelectedQuote = composerQuotesBySessionId[currentEffectiveSessionId]?
                                .trimmingCharacters(in: .whitespacesAndNewlines)
                                .isEmpty == false
                            guard state.attachedQuotes.isEmpty && !hasSelectedQuote else {
                                questionFollowUpNotice = "추가 질문에는 인용을 붙일 수 없어요. 인용을 빼고 다시 보내 주세요."
                                return
                            }
                            let liveSession = store.state.session ?? cachedSession
                            let liveDisconnected = isDisconnected(state: store.state)
                            let liveWritable = canCompose && !liveDisconnected && liveSession?.isArchived != true
                            let liveCapabilities = projectsStore?.state.serverCapabilities
                            guard Self.canOpenSideChat(
                                writable: liveWritable,
                                hasProjectRepository: projectRepository != nil,
                                session: liveSession,
                                capabilities: liveCapabilities,
                                providers: providers
                            ), let projectRepository else {
                                questionFollowUpNotice = Self.sideChatUnavailableReason(
                                    writable: liveWritable,
                                    hasProjectRepository: projectRepository != nil,
                                    session: liveSession,
                                    capabilities: liveCapabilities,
                                    providers: providers
                                ) ?? "읽기 전용 보조 대화를 시작할 수 없어 글을 그대로 보존했어요."
                                return
                            }
                            guard !isCreatingSideChat else { return }
                            let sentFollowUpDraft = state.composerText
                            let stepIndex = activeDockKey.map { questionDockStates[$0]?.clampedStepIndex(in: activeDockPayload) ?? 0 } ?? 0
                            let prompt = activeDockPayload.formatSideChatFollowUp(questionIndex: stepIndex, followUpText: trimmedFollowUp)
                            sideChatRequestGeneration &+= 1
                            let requestContext = SideActionRequestContext(
                                generation: sideChatRequestGeneration,
                                sessionId: currentEffectiveSessionId,
                                hostId: currentEffectiveHostId,
                                authContextKey: currentEffectiveAuthContextKey,
                                targetId: nil
                            )
                            isCreatingSideChat = true
                            questionFollowUpNotice = nil
                            Task {
                                defer {
                                    if sideChatRequestGeneration == requestContext.generation {
                                        isCreatingSideChat = false
                                    }
                                }
                                do {
                                    let created = try await projectRepository.createSideChat(
                                        sessionId: requestContext.sessionId,
                                        turnId: nil,
                                        question: prompt
                                    )
                                    guard requestContext.matches(
                                        currentGeneration: sideChatRequestGeneration,
                                        currentSessionId: currentEffectiveSessionId,
                                        currentHostId: currentEffectiveHostId,
                                        currentAuthContextKey: currentEffectiveAuthContextKey,
                                        currentTargetId: nil,
                                        isDisconnected: isDisconnected(state: store.state),
                                        requiresRepair: connectionStore?.state.requiresRepair == true
                                    ) else { return }
                                    if store.state.composerText == sentFollowUpDraft {
                                        store.send(.updateComposer(""))
                                    }
                                    onOpenSideChat?(created)
                                } catch {
                                    guard requestContext.matches(
                                        currentGeneration: sideChatRequestGeneration,
                                        currentSessionId: currentEffectiveSessionId,
                                        currentHostId: currentEffectiveHostId,
                                        currentAuthContextKey: currentEffectiveAuthContextKey,
                                        currentTargetId: nil,
                                        isDisconnected: isDisconnected(state: store.state),
                                        requiresRepair: connectionStore?.state.requiresRepair == true
                                    ) else { return }
                                    questionFollowUpNotice = UserFacingCopy.errorMessageKo(error)
                                }
                            }
                            return
                        }
                        if state.attachedQuotes.isEmpty {
                            let activeKey = currentEffectiveSessionId
                            if let selectedQuote = composerQuotesBySessionId[activeKey], !selectedQuote.isEmpty {
                                let originalDraft = store.state.composerText
                                let combined = NaraMessageActionPolicy.combineQuotedDraft(
                                    quote: selectedQuote,
                                    draft: originalDraft
                                )
                                let nextToken = store.state.nextSendToken + 1
                                pendingSentQuotesBySessionId[activeKey] = PendingSentQuote(
                                    sessionId: activeKey,
                                    sendToken: nextToken,
                                    quote: selectedQuote,
                                    combined: combined,
                                    originalDraft: originalDraft
                                )
                                store.send(.updateComposer(combined))
                                store.send(.sendMessage)
                                if store.state.activeSendToken != nextToken {
                                    pendingSentQuotesBySessionId.removeValue(forKey: activeKey)
                                    store.send(.updateComposer(originalDraft))
                                }
                            } else {
                                store.send(.sendMessage)
                            }
                            return
                        }
                        let activeClient = recallClient ?? connectionStore?.state.workspace?.conversationRecallClient()
                        let resolvedProjectId = sessionProjectId
                        let isConnected = (hostId != nil) && (connectionStore?.state.requiresRepair != true)
                        let requiresRepair = connectionStore?.state.requiresRepair ?? false
                        let quotesToVerify = state.attachedQuotes
                        let startSessionId = state.sessionId
                        let startHostId = hostId
                        let startPairedGeneration = connectionStore?.state.pairedGeneration
                        isVerifyingQuotes = true
                        Task {
                            defer { isVerifyingQuotes = false }
                            let verification = await NewSessionRecallController.verifySessionQuotesBeforeSend(
                                quotes: quotesToVerify,
                                targetProjectId: resolvedProjectId,
                                hostId: startHostId,
                                isConnected: isConnected,
                                requiresRepair: requiresRepair,
                                scope: sessionScope,
                                client: activeClient,
                                onUnauthorized: { connectionStore?.send(.sessionUnauthorized) }
                            )
                            let currentHostId = connectionStore?.state.activeProfile?.id ?? hostId
                            guard store.state.sessionId == startSessionId,
                                  hostId == startHostId,
                                  currentHostId == startHostId,
                                  connectionStore?.state.pairedGeneration == startPairedGeneration else {
                                return
                            }
                            switch verification {
                            case .success(let verifiedRefs):
                                let activeKey = currentEffectiveSessionId
                                if let selectedQuote = composerQuotesBySessionId[activeKey], !selectedQuote.isEmpty {
                                    let originalDraft = store.state.composerText
                                    let combined = NaraMessageActionPolicy.combineQuotedDraft(
                                        quote: selectedQuote,
                                        draft: originalDraft
                                    )
                                    let nextToken = store.state.nextSendToken + 1
                                    pendingSentQuotesBySessionId[activeKey] = PendingSentQuote(
                                        sessionId: activeKey,
                                        sendToken: nextToken,
                                        quote: selectedQuote,
                                        combined: combined,
                                        originalDraft: originalDraft
                                    )
                                    store.send(.updateComposer(combined))
                                    store.send(.sendMessageWithVerifiedQuotes(verifiedRefs))
                                    if store.state.activeSendToken != nextToken {
                                        pendingSentQuotesBySessionId.removeValue(forKey: activeKey)
                                        store.send(.updateComposer(originalDraft))
                                    }
                                } else {
                                    store.send(.sendMessageWithVerifiedQuotes(verifiedRefs))
                                }
                            case .failure(let reason):
                                store.send(.reportRecallSendBlocked(reason))
                            }
                        }
                    }
                )
                .composerMaterialPicker(
                    isPresented: $choosingMaterial,
                    access: materialAccess,
                    projectId: sessionProjectId
                )
            }
        }
    }
}

public struct SessionProgressObservationCard: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraMotionPausedAt) private var pausedAt
    private let reportedTodoLists: [SessionReportedTodoList]
    private let activeTodoPlan: ActiveTodoPlan?
    private let observedSubagents: [SessionObservedSubagent]
    private let isSubagentSheet: Bool
    private let parentTurnActive: Bool
    private let subagentStopPhases: [String: SubagentStopPhase]
    private let canStopSubagent: (SessionObservedSubagent) -> Bool
    private let onStopSubagent: ((SessionObservedSubagent) -> Void)?

    public init(
        reportedTodoLists: [SessionReportedTodoList],
        activeTodoPlan: ActiveTodoPlan? = nil,
        observedSubagents: [SessionObservedSubagent],
        isSubagentSheet: Bool = false,
        parentTurnActive: Bool = true,
        subagentStopPhases: [String: SubagentStopPhase] = [:],
        canStopSubagent: @escaping (SessionObservedSubagent) -> Bool = { _ in false },
        onStopSubagent: ((SessionObservedSubagent) -> Void)? = nil
    ) {
        self.reportedTodoLists = reportedTodoLists
        self.activeTodoPlan = activeTodoPlan
        self.observedSubagents = observedSubagents
        self.isSubagentSheet = isSubagentSheet
        self.parentTurnActive = parentTurnActive
        self.subagentStopPhases = subagentStopPhases
        self.canStopSubagent = canStopSubagent
        self.onStopSubagent = onStopSubagent
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let planState = ActiveTodoPlanState(activeTodoPlan)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            switch planState {
            case .neverEmitted:
                EmptyView()
            case .cleared(let clearedPlan):
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("AI 자율 실행 계획")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        StatusPill(text: "비워짐", tone: .idle)
                            .accessibilityIdentifier("session-active-todo-progress")
                    }
                    Text("AI가 현재 실행 계획을 명시적으로 비웠습니다(r\(clearedPlan.planRevision)). 사용자 체크리스트나 서버 완료 판정과는 별개입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-active-todo-cleared")
            case .active(let plan):
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("AI 자율 실행 계획")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        StatusPill(
                            text: "완료 \(plan.completedCount)/\(plan.totalCount)",
                            tone: plan.active ? .running : .idle
                        )
                        .accessibilityIdentifier("session-active-todo-progress")
                    }
                    Text("AI가 관리하는 임시 실행 계획입니다. 사용자 체크리스트나 서버의 완료 판정(run.done)과는 별개입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(plan.entries) { entry in
                        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                            StatusPill(text: entry.status.labelKo, tone: entry.status.tone)
                            Text(entry.text)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .accessibilityIdentifier("session-active-todo-\(entry.entryId)")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-active-todo-section")
            }

            if case .neverEmitted = planState, !reportedTodoLists.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("보고된 진행 체크리스트")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        if let latest = reportedTodoLists.last {
                            StatusPill(
                                text: "완료 \(latest.completedCount)/\(latest.totalCount)",
                                tone: latest.completedCount == latest.totalCount && latest.totalCount > 0 ? .done : .running
                            )
                            .accessibilityIdentifier("session-reported-todo-progress")
                        }
                    }
                    Text("에이전트가 보고한 계획 목록이며 실제 하위 작업 진행이나 서버의 완료 판정과는 별개입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    if let latest = reportedTodoLists.last {
                        ForEach(latest.todos) { todo in
                            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                StatusPill(text: todo.status.labelKo, tone: todo.status.tone)
                                Text(todo.text)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .accessibilityIdentifier("session-reported-todo-\(todo.id)")
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-reported-todo-section")
            }

            if isSubagentSheet {
                TimelineView(.periodic(from: .now, by: 1)) { context in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        ForEach(observedSubagents) { child in
                            subagentRow(child, now: pausedAt ?? context.date, palette: palette)
                        }
                    }
                }
            } else if !observedSubagents.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("제공자 관찰 하위 에이전트")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        KindTag("\(observedSubagents.count)개 관찰")
                    }
                    Text("제공자 스트림에서 실제로 관찰된 하위 작업의 시작·종료·연결 단절 수명입니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(observedSubagents) { child in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                                StatusPill(
                                    text: child.effectiveStatusLabelKo(parentTurnActive: parentTurnActive),
                                    tone: child.effectiveStatusTone(parentTurnActive: parentTurnActive)
                                )
                                if let agentType = child.agentType, !agentType.isEmpty {
                                    KindTag(agentType)
                                }
                                if let model = child.model, !model.isEmpty {
                                    KindTag(model)
                                }
                                KindTag(child.childThreadId)
                            }
                            if let desc = child.description, !desc.isEmpty {
                                Text(desc)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            if let summary = child.summary, !summary.isEmpty {
                                Text(summary)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            if let stats = child.stats {
                                let parts = [
                                    stats.totalTokens.map { "\($0.formatted()) 토큰" },
                                    stats.toolUses.map { "도구 \($0)회" },
                                    stats.durationMs.map { "\($0)ms" }
                                ].compactMap { $0 }
                                if !parts.isEmpty {
                                    Text(parts.joined(separator: " · "))
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg3)
                                }
                            }
                            subagentStopControls(child, palette: palette)
                        }
                        .padding(AgentFlowSpace.u2_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .accessibilityIdentifier("session-observed-subagent-\(child.childThreadId)")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("session-observed-subagents-section")
            }
        }
    }

    private func subagentRow(_ child: SessionObservedSubagent, now: Date, palette: AgentFlowPalette) -> some View {
        let name = [child.description, child.agentType].compactMap { $0 }.first { !$0.isEmpty } ?? "하위 작업"
        let statusText: String = {
            if child.isEffectivelyUnconfirmed(parentTurnActive: parentTurnActive) {
                return "확인할 수 없음"
            }
            return Self.sheetStatusLabel(child.status, waiting: child.waitingLabelKo)
        }()
        let detail = [
            child.model,
            child.elapsedSeconds(at: now).map { DurationCopy.elapsed(seconds: $0) },
            statusText
        ].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(verbatim: name)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            Text(verbatim: detail)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("session-subagent-sheet-detail-\(child.id)")
            subagentStopControls(child, palette: palette)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                .fill(palette.hov)
        )
    }

    private static func sheetStatusLabel(_ status: SessionSubagentLifecycleStatus, waiting: String? = nil) -> String {
        if status == .running, let waiting {
            return waiting
        }
        switch status {
        case .running: return "하는 중"
        case .completed: return "끝남"
        case .unknown: return "확인할 수 없음"
        default: return status.labelKo
        }
    }

    @ViewBuilder
    private func subagentStopControls(_ child: SessionObservedSubagent, palette: AgentFlowPalette) -> some View {
        let stopPhase = subagentStopPhases[child.id]
        if let onStopSubagent, canStopSubagent(child) {
            Button("이 작업 멈추기") {
                onStopSubagent(child)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .accessibilityIdentifier("session-subagent-stop-\(child.childThreadId)")
        } else if case .stopping = stopPhase {
            HStack(spacing: AgentFlowSpace.u1_5) {
                ProgressView()
                    .controlSize(.small)
                Text("멈춤 요청 중…")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
            }
            .accessibilityIdentifier("session-subagent-stopping-\(child.childThreadId)")
        } else if case .requested = stopPhase {
            StatusPill(text: "멈춤 요청됨", tone: .needs)
                .accessibilityIdentifier("session-subagent-stop-requested-\(child.childThreadId)")
        } else if case .unknown = stopPhase {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                StatusPill(text: "전달 결과 불명", tone: .needs)
                Text("자동 재시도하지 않습니다. 최신 상태를 확인해 주세요.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .accessibilityIdentifier("session-subagent-stop-unknown-\(child.childThreadId)")
        }
        if case .notice(let noticeText) = stopPhase {
            Text(noticeText)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("session-subagent-stop-notice-\(child.childThreadId)")
        }
    }
}

#if canImport(UIKit)
@MainActor
private final class SessionWindowBox {
    weak var window: UIWindow?
}

private struct SessionWindowTracker: UIViewRepresentable {
    let box: SessionWindowBox

    func makeUIView(context: Context) -> WindowTrackingView {
        let view = WindowTrackingView()
        view.isUserInteractionEnabled = false
        view.backgroundColor = .clear
        view.onWindowChange = { [box] window in
            box.window = window
        }
        return view
    }

    func updateUIView(_ uiView: WindowTrackingView, context: Context) {
        box.window = uiView.window
    }

    final class WindowTrackingView: UIView {
        var onWindowChange: ((UIWindow?) -> Void)?

        override func didMoveToWindow() {
            super.didMoveToWindow()
            onWindowChange?(window)
        }
    }
}
#endif

#if os(iOS)
private struct InteractivePopGestureEnabler: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Controller {
        Controller()
    }

    func updateUIViewController(_ uiViewController: Controller, context: Context) {
        uiViewController.enableInteractivePop()
    }

    static func dismantleUIViewController(_ uiViewController: Controller, coordinator: ()) {
        uiViewController.restoreInteractivePop()
    }

    final class Controller: UIViewController, UIGestureRecognizerDelegate {
        private weak var attachedNavigationController: UINavigationController?
        private weak var previousDelegate: UIGestureRecognizerDelegate?
        private var isAppeared = false
        private var didAttach = false
        private var previousIsEnabled: Bool?

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            isAppeared = true
            enableInteractivePop()
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            isAppeared = false
            if transitionCoordinator?.isInteractive != true {
                restoreInteractivePop()
            }
        }

        override func viewDidDisappear(_ animated: Bool) {
            super.viewDidDisappear(animated)
            isAppeared = false
            restoreInteractivePop()
        }

        func enableInteractivePop() {
            guard isAppeared,
                  let nav = navigationController,
                  let gesture = nav.interactivePopGestureRecognizer else {
                return
            }
            if !didAttach {
                if gesture.delegate !== self {
                    previousDelegate = gesture.delegate
                    previousIsEnabled = gesture.isEnabled
                }
                attachedNavigationController = nav
            }
            gesture.delegate = self
            gesture.isEnabled = true
            didAttach = true
        }

        func restoreInteractivePop() {
            guard didAttach else { return }
            if let gesture = (attachedNavigationController ?? navigationController)?.interactivePopGestureRecognizer {
                if gesture.delegate === self || gesture.delegate == nil {
                    gesture.delegate = previousDelegate
                }
                if let previousIsEnabled {
                    gesture.isEnabled = previousIsEnabled
                }
            }
            attachedNavigationController = nil
            previousDelegate = nil
            previousIsEnabled = nil
            didAttach = false
        }

        func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
            guard let nav = attachedNavigationController ?? navigationController else {
                return false
            }
            return nav.viewControllers.count > 1 && nav.transitionCoordinator == nil
        }
    }
}

private struct ProjectSessionBackToolbarItem: ToolbarContent {
    let color: Color
    let action: () -> Void

    var body: some ToolbarContent {
        if #available(iOS 26.0, macOS 26.0, *) {
            item.sharedBackgroundVisibility(.hidden)
        } else {
            item
        }
    }

    private var item: some ToolbarContent {
        ToolbarItem(placement: .topBarLeading) {
            AgentFlowCircleIconButton(
                systemName: "chevron.backward",
                accessibilityLabel: NaraCopy.backAction,
                accessibilityIdentifier: "session-back-button",
                action: action
            )
            .foregroundStyle(color)
        }
    }
}
#endif

private struct ProjectSessionInfoToolbarItem: ToolbarContent {
    let color: Color
    let action: () -> Void

    var body: some ToolbarContent {
        if #available(iOS 26.0, macOS 26.0, *) {
            item.sharedBackgroundVisibility(.hidden)
        } else {
            item
        }
    }

    private var item: some ToolbarContent {
        ToolbarItem(placement: .primaryAction) {
            AgentFlowCircleIconButton(
                systemName: "info.circle",
                accessibilityLabel: "스레드",
                accessibilityIdentifier: "session-info-button",
                placement: .toolbar,
                action: action
            )
            .foregroundStyle(color)
        }
    }
}
