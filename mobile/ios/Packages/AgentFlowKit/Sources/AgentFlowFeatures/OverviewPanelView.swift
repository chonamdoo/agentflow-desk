import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

package struct OverviewRefreshFetchers: Sendable {
    package var fetchFlow: @Sendable () async throws -> SessionFlowSnapshot
    package var fetchArtifacts: @Sendable () async throws -> [SessionArtifact]
    package var fetchWorkItems: @Sendable () async throws -> [SessionWorkItem]
    package var fetchDiff: @Sendable () async throws -> [DiffFile]
    package var fetchGitHub: @Sendable () async throws -> SessionGitHubLinks
    package var fetchSchedules: @Sendable () async throws -> SessionSchedulesSnapshot

    package init(
        fetchFlow: @escaping @Sendable () async throws -> SessionFlowSnapshot,
        fetchArtifacts: @escaping @Sendable () async throws -> [SessionArtifact],
        fetchWorkItems: @escaping @Sendable () async throws -> [SessionWorkItem],
        fetchDiff: @escaping @Sendable () async throws -> [DiffFile],
        fetchGitHub: @escaping @Sendable () async throws -> SessionGitHubLinks,
        fetchSchedules: @escaping @Sendable () async throws -> SessionSchedulesSnapshot = { .empty(sessionId: "") }
    ) {
        self.fetchFlow = fetchFlow
        self.fetchArtifacts = fetchArtifacts
        self.fetchWorkItems = fetchWorkItems
        self.fetchDiff = fetchDiff
        self.fetchGitHub = fetchGitHub
        self.fetchSchedules = fetchSchedules
    }
}

@MainActor
@Observable
public final class OverviewPanelModel {
    public private(set) var flow: SessionFlowSnapshot = .empty(sessionId: "")
    public private(set) var artifacts: [SessionArtifact] = []
    public private(set) var workItems: [SessionWorkItem] = []
    public private(set) var diffFiles: [DiffFile] = []
    public private(set) var githubLinks = SessionGitHubLinks(linkedPr: nil, linkedIssue: nil)
    public private(set) var schedules: SessionSchedulesSnapshot = .empty(sessionId: "")
    public private(set) var schedulesLoadError: String?
    public private(set) var isLoading = false
    public private(set) var loadError: String?
    public let liveSurfaceModel = LiveSurfaceMirrorViewModel()
    public let agentsViewModel = SessionAgentsViewModel()

    private var activeSessionId: String?
    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var loadGeneration: UInt64 = 0
    private var schedulesGeneration: UInt64 = 0
    private var sectionErrors: [String: String] = [:]
    private static let sectionErrorOrder = ["진행", "결과", "할 일", "변경 파일", "이슈 · PR", "스레드 자동화"]

    public init() {}

    public var workItemCounts: (done: Int, total: Int) {
        OverviewSummary.workItemsCounts(workItems)
    }

    public var diffTotals: (additions: Int, deletions: Int) {
        OverviewSummary.diffTotals(diffFiles)
    }

    public func reset(sessionId: String?, hostId: String?, authContextKey: String? = nil) {
        loadGeneration &+= 1
        schedulesGeneration &+= 1
        activeSessionId = sessionId
        activeHostId = hostId
        activeAuthContextKey = authContextKey
        flow = .empty(sessionId: sessionId ?? "")
        artifacts = []
        workItems = []
        diffFiles = []
        githubLinks = SessionGitHubLinks(linkedPr: nil, linkedIssue: nil)
        schedules = .empty(sessionId: sessionId ?? "")
        schedulesLoadError = nil
        sectionErrors = [:]
        loadError = nil
        isLoading = false
        liveSurfaceModel.close()
        agentsViewModel.reset(sessionId: sessionId, hostId: hostId, authContextKey: authContextKey)
    }

    package func refresh(
        sessionId: String,
        projectId: String?,
        hostId: String?,
        authContextKey: String,
        scope: MobileScope?,
        workspace: WorkspaceClient?,
        liveSurfaceCapabilities: LiveSurfaceCapabilities?,
        schedulesSupported: Bool = true,
        supportsSessionAgents: @MainActor () -> Bool = { false },
        isOffline: Bool = false,
        onAgentsUnauthorized: (@MainActor () -> Void)? = nil,
        onAgentsCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        if activeSessionId != sessionId || activeHostId != hostId || activeAuthContextKey != authContextKey {
            reset(sessionId: sessionId, hostId: hostId, authContextKey: authContextKey)
        }
        guard let workspace, let hostId, !hostId.isEmpty else {
            isLoading = false
            if isOffline {
                agentsViewModel.markOffline()
            }
            return
        }

        loadGeneration &+= 1
        let gen = loadGeneration
        isLoading = true

        let workItemsRepo = workspace.workItemsRepository()
        let liveSurfaceClient = workspace.liveSurfaceClient()
        let resolvedProjectId = projectId ?? ""
        let fetchers = OverviewRefreshFetchers(
            fetchFlow: { try await workspace.fetchSessionFlow(sessionId: sessionId) },
            fetchArtifacts: { try await workspace.listSessionArtifacts(sessionId: sessionId) },
            fetchWorkItems: { try await workItemsRepo.fetchWorkItems(sessionId: sessionId).workItems },
            fetchDiff: { try await workspace.fetchSessionDiff(sessionId: sessionId) },
            fetchGitHub: { try await workspace.fetchSessionGitHubLinks(sessionId: sessionId, projectId: resolvedProjectId) },
            fetchSchedules: {
                guard schedulesSupported else {
                    return .empty(sessionId: sessionId, isSupported: false)
                }
                return try await workspace.fetchSessionSchedules(sessionId: sessionId)
            }
        )

        async let liveSurfaceTask: Void = liveSurfaceModel.load(
            sessionId: sessionId,
            contextKey: authContextKey,
            scope: scope,
            capabilities: liveSurfaceCapabilities,
            client: liveSurfaceClient
        )
        async let agentsTask: Void = agentsViewModel.loadInitial(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            isAvailableNow: supportsSessionAgents,
            isOffline: isOffline,
            workspace: workspace,
            onUnauthorized: onAgentsUnauthorized,
            onCapabilityUnavailable: onAgentsCapabilityUnavailable
        )
        await applyRefresh(sessionId: sessionId, hostId: hostId, generation: gen, fetchers: fetchers)
        await liveSurfaceTask
        await agentsTask
    }

    package func refresh(
        sessionId: String,
        hostId: String?,
        fetchers: OverviewRefreshFetchers
    ) async {
        if activeSessionId != sessionId || activeHostId != hostId {
            reset(sessionId: sessionId, hostId: hostId)
        }
        guard let hostId, !hostId.isEmpty else {
            isLoading = false
            return
        }
        loadGeneration &+= 1
        let gen = loadGeneration
        isLoading = true
        await applyRefresh(sessionId: sessionId, hostId: hostId, generation: gen, fetchers: fetchers)
    }

    private func applyRefresh(
        sessionId: String,
        hostId: String,
        generation: UInt64,
        fetchers: OverviewRefreshFetchers
    ) async {
        schedulesGeneration &+= 1
        let schedGen = schedulesGeneration
        async let flowTask = Self.capture(fetchers.fetchFlow)
        async let artifactsTask = Self.capture(fetchers.fetchArtifacts)
        async let workItemsTask = Self.capture(fetchers.fetchWorkItems)
        async let diffTask = Self.capture(fetchers.fetchDiff)
        async let githubTask = Self.capture(fetchers.fetchGitHub)
        async let schedulesTask = Self.capture(fetchers.fetchSchedules)

        let (flowResult, artifactsResult, workItemsResult, diffResult, githubResult, schedulesResult) = await (
            flowTask,
            artifactsTask,
            workItemsTask,
            diffTask,
            githubTask,
            schedulesTask
        )

        guard !Task.isCancelled, loadGeneration == generation, activeSessionId == sessionId, activeHostId == hostId else {
            if loadGeneration == generation {
                isLoading = false
            }
            return
        }

        var nextSectionErrors: [String: String] = [:]
        var sawCancellation = false

        func recordFailure(label: String, error: Error) {
            if Self.isCancellationError(error) {
                sawCancellation = true
                return
            }
            nextSectionErrors[label] = UserFacingCopy.errorMessageKo(error)
        }

        switch flowResult {
        case .success(let value): flow = value
        case .failure(let error): recordFailure(label: "진행", error: error)
        }
        switch artifactsResult {
        case .success(let value): artifacts = value
        case .failure(let error): recordFailure(label: "결과", error: error)
        }
        switch workItemsResult {
        case .success(let value): workItems = value
        case .failure(let error): recordFailure(label: "할 일", error: error)
        }
        switch diffResult {
        case .success(let value): diffFiles = value
        case .failure(let error): recordFailure(label: "변경 파일", error: error)
        }
        switch githubResult {
        case .success(let value): githubLinks = value
        case .failure(let error): recordFailure(label: "이슈 · PR", error: error)
        }
        if schedulesGeneration == schedGen {
            switch schedulesResult {
            case .success(let value):
                schedules = value
                schedulesLoadError = nil
            case .failure(let error):
                if !Self.isCancellationError(error) {
                    schedulesLoadError = UserFacingCopy.errorMessageKo(error)
                }
                recordFailure(label: "스레드 자동화", error: error)
            }
        } else if let existingError = sectionErrors["스레드 자동화"] {
            nextSectionErrors["스레드 자동화"] = existingError
        }

        if !nextSectionErrors.isEmpty {
            sectionErrors = nextSectionErrors
            recomputeLoadError()
        } else if !sawCancellation {
            sectionErrors = [:]
            loadError = nil
        }
        isLoading = false
    }

    private func recomputeLoadError() {
        let orderedLabels = Self.sectionErrorOrder.filter { sectionErrors[$0] != nil }
        guard let firstLabel = orderedLabels.first, let detail = sectionErrors[firstLabel] else {
            loadError = nil
            return
        }
        let sectionList = orderedLabels.joined(separator: " · ")
        loadError = "\(sectionList): \(detail)"
    }

    private static func capture<T: Sendable>(_ operation: @Sendable () async throws -> T) async -> Result<T, Error> {
        do {
            return .success(try await operation())
        } catch {
            return .failure(error)
        }
    }

    private static func isCancellationError(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        if let urlError = error as? URLError, urlError.code == .cancelled { return true }
        return false
    }

    public func syncWorkItems(_ items: [SessionWorkItem], forSessionId sessionId: String, hostId: String?) {
        guard activeSessionId == sessionId, activeHostId == hostId else {
            return
        }
        workItems = items
    }

    package func reloadSchedules(
        sessionId: String,
        hostId: String?,
        workspace: WorkspaceClient?,
        isSupported: Bool = true
    ) async {
        guard activeSessionId == sessionId, activeHostId == hostId else { return }
        schedulesGeneration &+= 1
        let schedGen = schedulesGeneration
        guard isSupported else {
            schedules = .empty(sessionId: sessionId, isSupported: false)
            schedulesLoadError = nil
            sectionErrors.removeValue(forKey: "스레드 자동화")
            recomputeLoadError()
            return
        }
        guard let workspace else { return }
        do {
            let updated = try await workspace.fetchSessionSchedules(sessionId: sessionId)
            guard activeSessionId == sessionId, activeHostId == hostId, schedulesGeneration == schedGen else { return }
            schedules = updated
            schedulesLoadError = nil
            sectionErrors.removeValue(forKey: "스레드 자동화")
            recomputeLoadError()
        } catch {
            guard activeSessionId == sessionId, activeHostId == hostId, schedulesGeneration == schedGen else { return }
            if !Self.isCancellationError(error) {
                let message = UserFacingCopy.errorMessageKo(error)
                schedulesLoadError = message
                sectionErrors["스레드 자동화"] = message
                recomputeLoadError()
            }
        }
    }

    public static func reportedLiveSurfaceCapabilities(_ capabilities: LiveSurfaceCapabilities) -> LiveSurfaceCapabilities? {
        capabilities.isReported ? capabilities : nil
    }
}

public enum OverviewSheetDestination: String, Identifiable, Sendable {
    case schedules = "overview-schedules"
    case agents = "overview-agents"
    case servers = "overview-servers"
    case flowDetail = "overview-flow-detail"
    case artifacts = "overview-artifacts"
    case workItems = "overview-work-items"
    case diff = "overview-diff"
    case github = "overview-github"
    case background = "overview-background"
    case continuity = "overview-continuity"

    public var id: String { rawValue }
}

private func mapFlowStepState(_ state: SessionFlowStepState) -> NaraFlowStepState {
    switch state {
    case .pending: return .pending
    case .active: return .active
    case .waitingForHuman: return .waitingForHuman
    case .failed: return .failed
    case .done: return .done
    }
}

struct OverviewRightPanelView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.providerDirectory) private var providers

    let title: String
    let model: OverviewPanelModel
    let stores: AppStores
    let activeSession: (projectId: String, projectName: String, sessionId: String, title: String)?
    let matchedSession: ProjectSessionSummary?
    let currentProjectId: String?
    let onClosePanel: () -> Void
    let onOpenHostSwitcher: () -> Void
    let onOpenProjectDiff: (String) -> Void
    var onOpenAgentTarget: ((SessionAgentTarget) -> Void)? = nil
    var showCloseButton: Bool = false

    @State private var activeSheet: OverviewSheetDestination?
    @State private var lastPresentedSheet: OverviewSheetDestination?
    @State private var workItemsViewModel = SessionWorkItemsViewModel()
    @State private var activeWorkItemsDestination: SessionWorkItemsDestination?
    @State private var refreshNonce = 0
    @State private var realtimeRefreshNonce: UInt64 = 0
    @State private var lastLiveSessionRevisionKey = ""

    private var authContextKey: String {
        let profile = stores.connection.state.activeProfile
        return "\(profile?.id ?? "offline"):\(stores.connection.state.pairedGeneration):\(profile?.scope.rawValue ?? "none"):\(stores.connection.state.shouldPollInForeground ? "1" : "0")"
    }

    private var activeSessionScopeKey: String {
        let hostId = stores.connection.state.activeProfile?.id ?? "offline"
        let sessionId = activeSession?.sessionId ?? "none"
        return "\(hostId):\(sessionId)"
    }

    private var reportedLiveSurfaceCapabilities: LiveSurfaceCapabilities? {
        OverviewPanelModel.reportedLiveSurfaceCapabilities(stores.projects.state.serverCapabilities.liveSurface)
    }

    private var supportsSessionSchedules: Bool {
        stores.projects.state.serverCapabilities.supportsSessionSchedules
    }

    private var supportsSessionAgents: Bool {
        stores.projects.state.serverCapabilities.supportsSessionAgents
    }

    private var canDisplaySessionAgents: Bool {
        model.agentsViewModel.canDisplay(supportsSessionAgents: supportsSessionAgents)
    }

    private var isAgentsOffline: Bool {
        stores.hostResources.state.isOffline
            || stores.connection.state.activeProfile == nil
            || stores.connection.state.requiresRepair
    }

    private var realtimeStreamTaskId: String {
        let hostId = stores.connection.state.activeProfile?.id ?? "offline"
        let sessionId = activeSession?.sessionId ?? "none"
        let gen = stores.connection.state.pairedGeneration
        let repair = stores.connection.state.requiresRepair ? 1 : 0
        return "\(hostId):\(gen):\(sessionId):\(repair)"
    }

    private var agentsRealtimeTaskId: String {
        let hostId = stores.connection.state.activeProfile?.id ?? "offline"
        let sessionId = activeSession?.sessionId ?? "none"
        let gen = stores.connection.state.pairedGeneration
        let repair = stores.connection.state.requiresRepair ? 1 : 0
        return "\(hostId):\(gen):\(sessionId):\(repair):\(canDisplaySessionAgents ? 1 : 0)"
    }

    private var liveSessionRevisionKey: String {
        let sessionState = stores.projectSession.state
        guard let activeSession, sessionState.sessionId == activeSession.sessionId else {
            return ""
        }
        return "\(sessionState.session?.status ?? ""):\(sessionState.session?.isArchived == true ? 1 : 0):\(sessionState.isTurnInFlight ? 1 : 0):\(sessionState.realtimeOverviewRevision)"
    }

    private var refreshTaskId: String {
        let hostId = stores.connection.state.activeProfile?.id ?? "offline"
        let sessionId = activeSession?.sessionId ?? "none"
        let gen = stores.connection.state.pairedGeneration
        let caps = stores.projects.state.serverCapabilities.liveSurface
        let capsKey = "\(caps.isReported ? 1 : 0):\(caps.surface ? 1 : 0):\(caps.android ? 1 : 0):\(caps.ios ? 1 : 0):\(caps.chrome ? 1 : 0):\(caps.remoteControl ? 1 : 0):\(supportsSessionSchedules ? 1 : 0):\(supportsSessionAgents ? 1 : 0)"
        let matchedUpdatedMs = matchedSession?.updatedAt.map { Int64(($0.timeIntervalSince1970 * 1000).rounded()) } ?? 0
        let matchedKey = "\(matchedSession?.status ?? ""):\(matchedSession?.isArchived == true ? 1 : 0):\(matchedUpdatedMs)"
        return "\(hostId):\(gen):\(sessionId):\(authContextKey):\(capsKey):\(matchedKey):\(realtimeRefreshNonce):\(refreshNonce)"
    }

    private func syncWorkItemsIfLoadedForActiveSession() {
        guard let activeSession else { return }
        let hostId = stores.connection.state.activeProfile?.id
        guard workItemsViewModel.matchesLoadedScope(sessionId: activeSession.sessionId, hostId: hostId) else {
            return
        }
        model.syncWorkItems(workItemsViewModel.items, forSessionId: activeSession.sessionId, hostId: hostId)
    }

    private func openSheet(_ destination: OverviewSheetDestination) {
        if let sheetCoordinator {
            guard sheetCoordinator.presentSheet(id: destination.id) else { return }
        }
        lastPresentedSheet = destination
        activeSheet = destination
    }

    private func closeSheet(_ destination: OverviewSheetDestination) {
        if destination == .workItems {
            activeWorkItemsDestination = nil
            syncWorkItemsIfLoadedForActiveSession()
        }
        if activeSheet == destination {
            activeSheet = nil
        }
        sheetCoordinator?.dismissSheet(id: destination.id)
    }

    private func openLiveSurface() {
        let client = stores.connection.state.workspace?.liveSurfaceClient()
        if model.liveSurfaceModel.activeSurface != nil {
            model.liveSurfaceModel.openOverlay(client: client)
        } else {
            Task { await model.liveSurfaceModel.openDevices(client: client) }
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let hostResourcesState = stores.hostResources.state
        let hostLine = HostIdentityLine.text(
            profile: stores.connection.state.activeProfile,
            hostName: hostResourcesState.hostResources?.hostName
        )
        let visiblePressure = hostResourcesState.visiblePressureKind(now: Date())
        let pressureAlert = visiblePressure.flatMap {
            HostResourcesFormatter.formatPressureAlert(hostResourcesState.hostResources, kind: $0, compact: false)
        }
        let workCounts = model.workItemCounts
        let diffTotals = model.diffTotals
        let githubCount = model.githubLinks.linkedCount
        let liveDeviceName = model.liveSurfaceModel.activeDeviceName
        let agentsTrailing = model.agentsViewModel.trailingSummaryKo(
            supportsSessionAgents: supportsSessionAgents,
            isOffline: isAgentsOffline
        )
        let hasFailedAgents = model.agentsViewModel.hasFailedAgents(
            supportsSessionAgents: supportsSessionAgents
        )
        let completionChecks = (activeSession != nil && stores.projectSession.state.sessionId == activeSession?.sessionId)
            ? stores.projectSession.state.completionChecks
            : []
        let backgroundTrailing: String = {
            if let latest = completionChecks.last {
                let presentation = CompletionCheckPresentation(latest)
                return presentation.title.isEmpty ? presentation.badge : presentation.title
            }
            if matchedSession?.isActiveTurn == true {
                return "응답 진행 중"
            }
            return "없음"
        }()
        let continuityTrailing = stores.connection.state.profiles.count > 1
            ? "\(stores.connection.state.profiles.count)대"
            : ""
        let branchLabel = model.githubLinks.linkedPr?.headBranch?.trimmingCharacters(in: .whitespacesAndNewlines)
        let hostSummaryTitle: String = {
            let base = hostLine ?? "연결된 컴퓨터"
            if let branchLabel, !branchLabel.isEmpty {
                return "\(base) · \(branchLabel)"
            }
            return base
        }()

        VStack(spacing: 0) {
            NaraHead(
                title: title,
                actions: showCloseButton
                    ? [
                        NaraHeadAction(
                            id: "nara-right-panel-close",
                            systemImage: "xmark",
                            label: NaraCopy.closeAction,
                            action: onClosePanel
                        )
                    ]
                    : []
            )
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let activeSession {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(verbatim: matchedSession?.title ?? activeSession.title)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .lineLimit(1)
                                .truncationMode(.tail)
                            Spacer(minLength: AgentFlowSpace.u1)
                            if let statusLabel = matchedSession?.statusLabelKo, !statusLabel.isEmpty {
                                HStack(spacing: AgentFlowSpace.u1) {
                                    Circle()
                                        .fill(matchedSession?.isActiveTurn == true ? palette.running : (matchedSession?.statusTone == .done ? palette.done : palette.fg3))
                                        .frame(width: AgentFlowSpace.u1_5, height: AgentFlowSpace.u1_5)
                                    Text(statusLabel)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(matchedSession?.isActiveTurn == true ? palette.running : palette.fg3)
                                }
                                .accessibilityIdentifier("overview-session-status")
                            }
                        }
                    } else if let statusLabel = matchedSession?.statusLabelKo, !statusLabel.isEmpty {
                        NaraRow(
                            title: "상태",
                            trailingText: statusLabel,
                            state: matchedSession?.statusTone == .done ? .done : .normal
                        ) {
                            EmptyView()
                        }
                        .accessibilityIdentifier("overview-session-status")
                    }
                    if let hostLine, !hostLine.isEmpty {
                        NaraRow(
                            title: hostSummaryTitle,
                            trailingText: hostResourcesState.isOffline ? "연결 끊김" : "전환",
                            state: .normal,
                            action: onOpenHostSwitcher
                        ) {
                            Image(systemName: "desktopcomputer")
                                .foregroundStyle(palette.fg2)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("overview-host-identity-row")
                    }

                    if let pressureAlert {
                        let detail = [pressureAlert.reason, pressureAlert.metrics]
                            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                            .filter { !$0.isEmpty }
                            .joined(separator: "\n")
                        NaraNote(
                            message: pressureAlert.title,
                            reason: detail.isEmpty ? nil : detail,
                            tone: .neutral
                        )
                    }

                    if activeSession != nil {
                        if let loadError = model.loadError {
                            NaraNote(
                                message: "요약 정보를 불러오지 못했어요",
                                reason: loadError,
                                tone: .failed,
                                actionTitle: "다시 시도",
                                actionIdentifier: "overview-refresh-retry-button",
                                onAction: { refreshNonce &+= 1 }
                            )
                            .accessibilityIdentifier("overview-load-error-note")
                        }
                        if model.flow.shouldDisplay {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    SectionHeading(text: "진행")
                                    Spacer(minLength: AgentFlowSpace.u1)
                                    Button {
                                        openSheet(.flowDetail)
                                    } label: {
                                        Text("자세히")
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.fg2)
                                            .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd, alignment: .trailing)
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("overview-flow-detail-button")
                                }
                                NaraFlow(
                                    steps: model.flow.steps.map { step in
                                        NaraFlowStep(
                                            id: step.id,
                                            title: step.title,
                                            owner: step.owner,
                                            state: mapFlowStepState(step.state)
                                        )
                                    }
                                )
                                .accessibilityIdentifier("overview-flow-view")
                            }
                        }

                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            if supportsSessionSchedules {
                                NaraRow(
                                    title: "스레드 자동화",
                                    trailingText: model.schedulesLoadError != nil ? "불러오기 실패" : model.schedules.trailingSummaryKo,
                                    state: model.schedulesLoadError != nil ? .failed : .normal,
                                    action: { openSheet(.schedules) }
                                ) {
                                    Image(systemName: "calendar.badge.clock")
                                        .foregroundStyle(palette.fg2)
                                        .accessibilityHidden(true)
                                }
                                .accessibilityIdentifier("overview-schedules-row")
                            }

                            if canDisplaySessionAgents {
                                NaraRow(
                                    title: "작업 중인 에이전트",
                                    trailingText: agentsTrailing,
                                    state: hasFailedAgents ? .failed : .normal,
                                    action: { openSheet(.agents) }
                                ) {
                                    Image(systemName: "person.2")
                                        .foregroundStyle(palette.fg2)
                                        .accessibilityHidden(true)
                                }
                                .accessibilityIdentifier("overview-agents-row")
                            }

                            NaraRow(
                                title: "실행 중인 서버",
                                trailingText: "\(hostResourcesState.servers.count)개",
                                state: .normal,
                                action: { openSheet(.servers) }
                            ) {
                                Image(systemName: "server.rack")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-servers-row")

                            NaraRow(
                                title: "결과",
                                trailingText: OverviewSummary.artifactsTrailing(count: model.artifacts.count),
                                state: .normal,
                                action: { openSheet(.artifacts) }
                            ) {
                                Image(systemName: "doc")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-artifacts-row")

                            NaraRow(
                                title: "할 일",
                                trailingText: OverviewSummary.workItemsTrailing(done: workCounts.done, total: workCounts.total),
                                state: .normal,
                                action: { openSheet(.workItems) }
                            ) {
                                Image(systemName: "checklist")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-work-items-row")

                            NaraRow(
                                title: "변경 파일",
                                trailingText: OverviewSummary.diffTrailing(additions: diffTotals.additions, deletions: diffTotals.deletions),
                                state: .normal,
                                action: { openSheet(.diff) }
                            ) {
                                Image(systemName: "arrow.left.arrow.right")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-diff-row")

                            NaraRow(
                                title: "이슈 · PR",
                                trailingText: OverviewSummary.githubTrailing(count: githubCount),
                                state: .normal,
                                action: { openSheet(.github) }
                            ) {
                                Image(systemName: "link")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-github-row")

                            NaraRow(
                                title: "실행 화면",
                                trailingText: OverviewSummary.liveSurfaceTrailing(deviceName: liveDeviceName),
                                state: .normal,
                                action: openLiveSurface
                            ) {
                                Image(systemName: "display")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-live-surface-row")
                        }

                        Divider().overlay(palette.line)

                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            NaraRow(
                                title: "백그라운드 작업",
                                trailingText: backgroundTrailing,
                                state: .normal,
                                action: { openSheet(.background) }
                            ) {
                                Image(systemName: "waveform.path.ecg")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-background-row")

                            NaraRow(
                                title: "다른 기기에서 이어보기",
                                trailingText: continuityTrailing.isEmpty ? nil : continuityTrailing,
                                state: .normal,
                                action: { openSheet(.continuity) }
                            ) {
                                Image(systemName: "iphone.and.arrow.forward")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            .accessibilityIdentifier("overview-continuity-row")
                        }
                    } else {
                        HostServersSectionView(
                            servers: hostResourcesState.servers,
                            currentProjectId: currentProjectId,
                            onOpenLiveSurface: nil
                        )
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowSpace.u2)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(palette.lift)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-right-panel")
        .onChange(of: activeSessionScopeKey, initial: true) { _, _ in
            workItemsViewModel.reset(
                sessionId: activeSession?.sessionId,
                hostId: stores.connection.state.activeProfile?.id
            )
            activeWorkItemsDestination = nil
            lastLiveSessionRevisionKey = ""
        }
        .task(id: liveSessionRevisionKey) {
            guard activeSession != nil, !liveSessionRevisionKey.isEmpty else { return }
            if lastLiveSessionRevisionKey.isEmpty {
                lastLiveSessionRevisionKey = liveSessionRevisionKey
                return
            }
            guard lastLiveSessionRevisionKey != liveSessionRevisionKey else { return }
            lastLiveSessionRevisionKey = liveSessionRevisionKey
            try? await Task.sleep(for: .milliseconds(200))
            guard !Task.isCancelled else { return }
            realtimeRefreshNonce &+= 1
        }
        .task(id: realtimeStreamTaskId) {
            guard let activeSession, !stores.connection.state.requiresRepair else { return }
            var debounceTask: Task<Void, Never>?
            defer { debounceTask?.cancel() }
            for await event in stores.roomRealtimeClient.streamSessionEvents(sessionId: activeSession.sessionId) {
                if Task.isCancelled { break }
                switch event {
                case .schedulesUpdated, .terminal, .changed, .resync, .autonomyUpdated, .deleted:
                    debounceTask?.cancel()
                    debounceTask = Task {
                        try? await Task.sleep(for: .milliseconds(200))
                        guard !Task.isCancelled else { return }
                        realtimeRefreshNonce &+= 1
                    }
                default:
                    break
                }
            }
        }
        .onChange(of: supportsSessionAgents) { _, available in
            model.agentsViewModel.syncCapability(available: available)
            if !available && activeSheet == .agents {
                closeSheet(.agents)
            }
        }
        .onChange(of: isAgentsOffline) { _, offline in
            if offline {
                model.agentsViewModel.markOffline()
            }
        }
        .task(id: agentsRealtimeTaskId) {
            guard let activeSession,
                  !stores.connection.state.requiresRepair,
                  canDisplaySessionAgents else {
                return
            }
            for await event in stores.roomRealtimeClient.streamSessionAgentsEvents(sessionId: activeSession.sessionId) {
                if Task.isCancelled { break }
                await model.agentsViewModel.handleRealtimeEvent(
                    event,
                    sessionId: activeSession.sessionId,
                    hostId: stores.connection.state.activeProfile?.id,
                    authContextKey: authContextKey,
                    isAvailableNow: { stores.projects.state.serverCapabilities.supportsSessionAgents },
                    isOffline: isAgentsOffline,
                    workspace: stores.connection.state.workspace,
                    onUnauthorized: { stores.connection.send(.sessionUnauthorized) },
                    onCapabilityUnavailable: {
                        if activeSheet == .agents {
                            closeSheet(.agents)
                        }
                    }
                )
            }
        }
        .task(id: refreshTaskId) {
            guard let activeSession else {
                model.reset(
                    sessionId: nil,
                    hostId: stores.connection.state.activeProfile?.id,
                    authContextKey: authContextKey
                )
                return
            }
            await model.refresh(
                sessionId: activeSession.sessionId,
                projectId: activeSession.projectId.isEmpty ? nil : activeSession.projectId,
                hostId: stores.connection.state.activeProfile?.id,
                authContextKey: authContextKey,
                scope: stores.connection.state.activeProfile?.scope,
                workspace: stores.connection.state.workspace,
                liveSurfaceCapabilities: reportedLiveSurfaceCapabilities,
                schedulesSupported: supportsSessionSchedules,
                supportsSessionAgents: { stores.projects.state.serverCapabilities.supportsSessionAgents },
                isOffline: isAgentsOffline,
                onAgentsUnauthorized: { stores.connection.send(.sessionUnauthorized) },
                onAgentsCapabilityUnavailable: {
                    if activeSheet == .agents {
                        closeSheet(.agents)
                    }
                }
            )
        }
        .sheet(
            item: $activeSheet,
            onDismiss: {
                for dest in [
                    OverviewSheetDestination.schedules,
                    .agents,
                    .servers,
                    .flowDetail,
                    .artifacts,
                    .workItems,
                    .diff,
                    .github,
                    .background,
                    .continuity
                ] {
                    sheetCoordinator?.dismissSheet(id: dest.id)
                }
                if lastPresentedSheet == .workItems {
                    activeWorkItemsDestination = nil
                    syncWorkItemsIfLoadedForActiveSession()
                }
                lastPresentedSheet = nil
            }
        ) { destination in
            sheetContent(for: destination)
        }
        #if os(iOS)
        .fullScreenCover(
            isPresented: Binding(
                get: { model.liveSurfaceModel.isPresented },
                set: { if !$0 { model.liveSurfaceModel.dismiss(client: stores.connection.state.workspace?.liveSurfaceClient()) } }
            )
        ) {
            LiveSurfaceStageView(
                viewModel: model.liveSurfaceModel,
                client: stores.connection.state.workspace?.liveSurfaceClient()
            )
        }
        #else
        .sheet(
            isPresented: Binding(
                get: { model.liveSurfaceModel.isPresented },
                set: { if !$0 { model.liveSurfaceModel.dismiss(client: stores.connection.state.workspace?.liveSurfaceClient()) } }
            )
        ) {
            LiveSurfaceStageView(
                viewModel: model.liveSurfaceModel,
                client: stores.connection.state.workspace?.liveSurfaceClient()
            )
        }
        #endif
    }

    @ViewBuilder
    private func sheetContent(for destination: OverviewSheetDestination) -> some View {
        switch destination {
        case .schedules:
            OverviewSchedulesSheet(
                snapshot: model.schedules,
                loadError: model.schedulesLoadError,
                workspace: stores.connection.state.workspace,
                canMutate: stores.connection.state.canEditWorkspace && !stores.halt.state.estop.active,
                onReload: {
                    if let activeSession {
                        await model.reloadSchedules(
                            sessionId: activeSession.sessionId,
                            hostId: stores.connection.state.activeProfile?.id,
                            workspace: stores.connection.state.workspace,
                            isSupported: supportsSessionSchedules
                        )
                    }
                },
                onClose: { closeSheet(.schedules) }
            )
        case .agents:
            if canDisplaySessionAgents, let activeSession {
                let canControlAgents = stores.connection.state.canEditWorkspace
                    && !stores.halt.state.estop.active
                    && (stores.hostMode.state.status?.mode == nil || stores.hostMode.state.status?.mode == .normal)
                    && !isAgentsOffline
                    && matchedSession?.isArchived != true
                let sessionState = stores.projectSession.state
                let parentTurnActive = sessionState.sessionId == activeSession.sessionId
                    && (sessionState.isTurnInFlight || sessionState.isSending || matchedSession?.isActiveTurn == true)
                OverviewAgentsSheet(
                    agentsModel: model.agentsViewModel,
                    isAvailableNow: { stores.projects.state.serverCapabilities.supportsSessionAgents },
                    isOffline: isAgentsOffline,
                    sessionId: activeSession.sessionId,
                    hostId: stores.connection.state.activeProfile?.id,
                    authContextKey: authContextKey,
                    workspace: stores.connection.state.workspace,
                    canMutate: canControlAgents,
                    resolveStoppableControlItemId: canControlAgents ? { agent in
                        OverviewAgentsSheet.resolveStoppableControlItemId(
                            for: agent,
                            activeSessionId: activeSession.sessionId,
                            sessionState: sessionState,
                            fallbackProvider: matchedSession?.provider,
                            providers: providers,
                            sessionScope: stores.connection.state.activeProfile?.scope,
                            estopActive: stores.halt.state.estop.active,
                            hostMode: stores.hostMode.state.status?.mode,
                            connectionAllowsControl: stores.connection.state.canEditWorkspace,
                            parentTurnActive: parentTurnActive
                        )
                    } : nil,
                    onStopSubagentItemId: canControlAgents ? { controlItemId in
                        stores.projectSession.send(
                            .stopSubagent(
                                itemId: controlItemId,
                                sessionScope: stores.connection.state.activeProfile?.scope,
                                estopActive: stores.halt.state.estop.active,
                                hostMode: stores.hostMode.state.status?.mode,
                                connectionAllowsControl: stores.connection.state.canEditWorkspace
                            )
                        )
                    } : nil,
                    onSendInstruction: canControlAgents ? { agent, text in
                        guard let targetId = agent.target?.targetSessionId, !targetId.isEmpty else {
                            throw DomainError.invalidInput("지시를 전달할 대상 세션을 찾지 못했어요.")
                        }
                        _ = try await stores.projectRepo.sendSessionMessage(
                            sessionId: targetId,
                            text: text,
                            model: nil
                        )
                    } : nil,
                    onUnauthorized: { stores.connection.send(.sessionUnauthorized) },
                    onCapabilityUnavailable: { closeSheet(.agents) },
                    onSelectTarget: { target in
                        guard target.isNavigable else { return }
                        closeSheet(.agents)
                        onOpenAgentTarget?(target)
                    },
                    onClose: { closeSheet(.agents) }
                )
            } else {
                EmptyView()
            }
        case .servers:
            OverviewServersSheet(
                servers: stores.hostResources.state.servers,
                currentProjectId: currentProjectId,
                onOpenLiveSurface: (activeSession != nil && (model.liveSurfaceModel.activeSurface != nil || model.liveSurfaceModel.canOpenDevices))
                    ? {
                        closeSheet(.servers)
                        openLiveSurface()
                    }
                    : nil,
                onClose: { closeSheet(.servers) }
            )
        case .background:
            let checks = (activeSession != nil && stores.projectSession.state.sessionId == activeSession?.sessionId)
                ? stores.projectSession.state.completionChecks
                : []
            OverviewBackgroundSheet(
                isSessionActive: matchedSession?.isActiveTurn == true,
                completionChecks: checks,
                onClose: { closeSheet(.background) }
            )
        case .continuity:
            OverviewContinuitySheet(
                connection: stores.connection,
                onOpenHostSwitcher: {
                    closeSheet(.continuity)
                    onOpenHostSwitcher()
                },
                onClose: { closeSheet(.continuity) }
            )
        case .flowDetail:
            OverviewFlowDetailSheet(
                snapshot: model.flow,
                onClose: { closeSheet(.flowDetail) }
            )
        case .artifacts:
            OverviewArtifactsSheet(
                artifacts: model.artifacts,
                fetchContent: stores.connection.state.workspace.map { workspace in
                    { artifact in
                        try await workspace.fetchSessionArtifactContent(
                            artifactId: artifact.id,
                            mediaType: artifact.mediaType,
                            expectedSizeBytes: artifact.sizeBytes
                        )
                    }
                },
                onClose: { closeSheet(.artifacts) }
            )
        case .workItems:
            if let activeSession {
                OverviewWorkItemsSheet(
                    sessionId: activeSession.sessionId,
                    hostId: stores.connection.state.activeProfile?.id,
                    authContextKey: authContextKey,
                    isExpired: stores.connection.state.requiresRepair,
                    canMutate: stores.connection.state.canEditWorkspace && !stores.halt.state.estop.active,
                    repository: stores.connection.state.workspace?.workItemsRepository(),
                    viewModel: workItemsViewModel,
                    destination: $activeWorkItemsDestination,
                    onItemsChanged: { items in
                        model.syncWorkItems(
                            items,
                            forSessionId: activeSession.sessionId,
                            hostId: stores.connection.state.activeProfile?.id
                        )
                    },
                    onClose: { closeSheet(.workItems) }
                )
            } else {
                NaraSheet(title: "할 일", onClose: { closeSheet(.workItems) }) {
                    EmptyStateCard(title: "열린 대화가 없어요", detail: "대화를 선택하면 할 일을 볼 수 있어요.")
                }
            }
        case .diff:
            OverviewDiffSheet(
                files: model.diffFiles,
                projectId: currentProjectId,
                onOpenProjectDiff: { projectId in
                    closeSheet(.diff)
                    onOpenProjectDiff(projectId)
                },
                onClose: { closeSheet(.diff) }
            )
        case .github:
            OverviewGitHubLinksSheet(
                links: model.githubLinks,
                projectId: currentProjectId,
                onOpenProjectDiff: { projectId in
                    closeSheet(.github)
                    onOpenProjectDiff(projectId)
                },
                onClose: { closeSheet(.github) }
            )
        }
    }
}

struct OverviewHostSwitcherSheet: View {
    static let sheetId = "overview-host-switcher"

    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    let onPair: () -> Void
    let onClose: () -> Void
    @State private var switchingProfileId: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = connection.state
        NaraSheet(title: "실행 컴퓨터", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let error = state.profileActionError, !error.isEmpty {
                    NaraNote(message: "컴퓨터를 바꾸지 못했어요", reason: error, tone: .failed)
                }
                if state.profiles.isEmpty {
                    EmptyStateCard(title: "등록된 컴퓨터가 없어요", detail: "새 컴퓨터를 연결해서 시작해 보세요.")
                } else {
                    ForEach(state.profiles) { profile in
                        let isActive = state.activeProfile?.id == profile.id
                        let isSwitching = state.profileAction == .select(profile.id)
                        NaraRow(
                            title: profile.label,
                            subtitle: profile.transport == .loopback ? "로컬" : "원격",
                            trailingText: isActive ? "사용 중" : (isSwitching ? "전환 중…" : "선택"),
                            state: isActive ? .selected : .normal,
                            action: (!isActive && state.canChangeProfiles) ? {
                                switchingProfileId = profile.id
                                connection.send(.selectProfile(profile.id))
                            } : nil
                        ) {
                            Image(systemName: isActive ? "checkmark.circle.fill" : "desktopcomputer")
                                .foregroundStyle(isActive ? palette.fg : palette.fg3)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("overview-host-option-\(profile.id)")
                    }
                }
                Button("새 컴퓨터 연결") {
                    onPair()
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                .accessibilityIdentifier("overview-host-pair-button")
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .onChange(of: state.profileAction) { _, newAction in
            guard newAction == nil, let targetId = switchingProfileId else { return }
            switchingProfileId = nil
            if state.activeProfile?.id == targetId && (state.profileActionError?.isEmpty ?? true) {
                onClose()
            }
        }
        .onChange(of: state.activeProfile?.id) { _, newProfileId in
            guard let targetId = switchingProfileId, newProfileId == targetId else { return }
            if state.profileAction == nil && (state.profileActionError?.isEmpty ?? true) {
                switchingProfileId = nil
                onClose()
            }
        }
        .accessibilityIdentifier("overview-host-switcher-sheet")
    }
}

struct OverviewFlowDetailSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let snapshot: SessionFlowSnapshot
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(title: snapshot.title ?? "진행 흐름", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if snapshot.shouldDisplay {
                    NaraFlow(
                        steps: snapshot.steps.map { step in
                            NaraFlowStep(
                                id: step.id,
                                title: step.title,
                                owner: step.owner,
                                state: mapFlowStepState(step.state)
                            )
                        }
                    )
                }
                ForEach(snapshot.steps) { step in
                    NaraRow(
                        title: step.title,
                        subtitle: step.detail ?? step.owner,
                        trailingText: step.state.labelKo,
                        state: step.state == .failed ? .failed : (step.state == .done ? .done : .normal)
                    ) {
                        Image(systemName: step.state == .done ? "checkmark.circle.fill" : (step.state == .failed ? "xmark.circle.fill" : "circle"))
                            .foregroundStyle(step.state == .failed ? palette.failed : palette.fg3)
                            .accessibilityHidden(true)
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-flow-detail-sheet")
    }
}

struct OverviewArtifactsSheet: View {
    private enum PreviewState: Equatable {
        case idle
        case loading
        case loaded(SessionArtifactPreviewContent)
        case failed(String)
    }

    @Environment(\.colorScheme) private var colorScheme
    let artifacts: [SessionArtifact]
    let fetchContent: ((SessionArtifact) async throws -> SessionArtifactPreviewContent)?
    let onClose: () -> Void

    @State private var selectedArtifact: SessionArtifact?
    @State private var pendingExecutable: SessionArtifact?
    @State private var previewState: PreviewState = .idle
    @State private var previewLoadGeneration: UInt64 = 0
    @State private var activePreviewTask: Task<Void, Never>?

    init(
        artifacts: [SessionArtifact],
        fetchContent: ((SessionArtifact) async throws -> SessionArtifactPreviewContent)? = nil,
        onClose: @escaping () -> Void
    ) {
        self.artifacts = artifacts
        self.fetchContent = fetchContent
        self.onClose = onClose
    }

    private func cancelPreviewTask() {
        previewLoadGeneration &+= 1
        activePreviewTask?.cancel()
        activePreviewTask = nil
    }

    private func handlePreviewCancellation(generation: UInt64, artifactId: String) {
        guard previewLoadGeneration == generation else { return }
        activePreviewTask = nil
        if selectedArtifact?.id == artifactId {
            previewState = .idle
        }
    }

    private func loadPreview(for artifact: SessionArtifact) {
        cancelPreviewTask()
        guard let fetchContent else {
            previewState = .failed("연결된 컴퓨터가 없어 파일 내용을 볼 수 없어요.")
            return
        }
        if let rejection = SessionArtifactPreviewDecoder.sizeLimitRejectionMessage(
            byteCount: artifact.sizeBytes,
            mediaType: artifact.mediaType
        ) {
            previewState = .failed(rejection)
            return
        }
        let gen = previewLoadGeneration
        previewState = .loading
        activePreviewTask = Task {
            do {
                let content = try await fetchContent(artifact)
                guard !Task.isCancelled else {
                    handlePreviewCancellation(generation: gen, artifactId: artifact.id)
                    return
                }
                guard previewLoadGeneration == gen, selectedArtifact?.id == artifact.id else { return }
                activePreviewTask = nil
                previewState = .loaded(content)
            } catch let error as SessionArtifactPreviewError {
                guard !Task.isCancelled else {
                    handlePreviewCancellation(generation: gen, artifactId: artifact.id)
                    return
                }
                guard previewLoadGeneration == gen, selectedArtifact?.id == artifact.id else { return }
                activePreviewTask = nil
                switch error {
                case .tooLarge(let messageKo):
                    previewState = .failed(messageKo)
                }
            } catch {
                if error is CancellationError || (error as? URLError)?.code == .cancelled || Task.isCancelled {
                    handlePreviewCancellation(generation: gen, artifactId: artifact.id)
                    return
                }
                guard previewLoadGeneration == gen, selectedArtifact?.id == artifact.id else { return }
                activePreviewTask = nil
                previewState = .failed("파일 내용을 불러오지 못했어요.")
            }
        }
    }

    private func selectArtifact(_ artifact: SessionArtifact, autoLoadContent: Bool) {
        cancelPreviewTask()
        previewState = .idle
        selectedArtifact = artifact
        if autoLoadContent {
            loadPreview(for: artifact)
        }
    }

    private func returnToList() {
        cancelPreviewTask()
        previewState = .idle
        selectedArtifact = nil
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: selectedArtifact == nil ? "결과" : "결과 정보",
            onClose: {
                cancelPreviewTask()
                onClose()
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let artifact = selectedArtifact {
                    KeyValueCard(rows: [
                        ("이름", artifact.name),
                        ("종류", artifact.kind),
                        ("형식", artifact.mediaType),
                        ("크기", artifact.sizeLabel),
                        ("경로", artifact.path),
                        ("생성 시각", artifact.createdAt.isEmpty ? "기록 없음" : artifact.createdAt)
                    ])
                    if artifact.isExecutable {
                        NaraNote(
                            message: "실행하지 않는 읽기 전용 내용 보기",
                            reason: "보안을 위해 파일 내용을 글자로만 확인해요.",
                            tone: .neutral
                        )
                    }
                    switch previewState {
                    case .idle:
                        if fetchContent != nil {
                            Button("내용 보기") {
                                loadPreview(for: artifact)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                            .accessibilityIdentifier("overview-artifact-preview-button")
                        }
                    case .loading:
                        HStack(spacing: AgentFlowSpace.u2) {
                            ProgressView()
                            Text("내용을 불러오는 중…")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(AgentFlowSpace.u2)
                        .accessibilityIdentifier("overview-artifact-preview-loading")
                    case .loaded(let content):
                        switch content {
                        case .text(let text, let isTruncated):
                            if text.isEmpty {
                                NaraNote(message: "비어 있는 파일이에요", tone: .neutral)
                                    .accessibilityIdentifier("overview-artifact-preview-empty")
                            } else {
                                if isTruncated {
                                    NaraNote(
                                        message: "파일 앞부분만 보여 주고 있어요",
                                        reason: "안전을 위해 최대 \(OverviewSummary.formatByteSize(Int64(SessionArtifactPreviewDecoder.maxPreviewBytes)))까지 읽기 전용으로 표시해요.",
                                        tone: .neutral
                                    )
                                }
                                ScrollView([.horizontal, .vertical], showsIndicators: true) {
                                    Text(verbatim: text)
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg)
                                        .textSelection(.enabled)
                                        .frame(maxWidth: .infinity, alignment: .topLeading)
                                        .padding(AgentFlowSpace.u2)
                                }
                                .frame(maxWidth: .infinity, minHeight: 80, maxHeight: 320, alignment: .topLeading)
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.s1)
                                )
                                .accessibilityIdentifier("overview-artifact-preview-text")
                            }
                        case .binary(let byteCount):
                            NaraNote(
                                message: "이진 파일이라 글자로 보여 줄 수 없어요",
                                reason: "크기 \(OverviewSummary.formatByteSize(Int64(byteCount))) · 안전한 읽기 전용 미리 보기를 지원하지 않는 형식이에요.",
                                tone: .neutral
                            )
                            .accessibilityIdentifier("overview-artifact-preview-binary")
                        }
                    case .failed(let message):
                        NaraNote(message: message, tone: .failed)
                            .accessibilityIdentifier("overview-artifact-preview-error")
                    }
                    Button("목록으로") {
                        returnToList()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                } else if artifacts.isEmpty {
                    EmptyStateCard(title: "만들어진 결과가 없어요", detail: "이 대화에서 생성된 파일이 여기에 모여요.")
                } else {
                    ForEach(artifacts) { artifact in
                        NaraOut(
                            name: artifact.name,
                            author: artifact.isExecutable ? "실행 파일" : artifact.kind,
                            kindIcon: artifact.kindIcon,
                            sizeLabel: artifact.sizeLabel,
                            status: .draft
                        ) {
                            if artifact.isExecutable {
                                pendingExecutable = artifact
                            } else {
                                selectArtifact(artifact, autoLoadContent: false)
                            }
                        }
                        .accessibilityIdentifier("overview-artifact-\(artifact.id)")
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .naraManagedAlert(
            model: pendingExecutable.map { artifact in
                NaraAlertModel(
                    id: "overview-artifact-exec-\(artifact.id)",
                    title: "바로 열 수 없는 파일이에요",
                    message: "'\(artifact.name)'은(는) 실행할 수 있는 파일이라 안전을 위해 실행하지 않고 읽기 전용 내용만 볼 수 있어요.",
                    primaryLabel: "내용 보기",
                    secondaryLabel: "닫기"
                )
            },
            onPrimary: {
                if let artifact = pendingExecutable {
                    pendingExecutable = nil
                    selectArtifact(artifact, autoLoadContent: true)
                }
            },
            onSecondary: {
                pendingExecutable = nil
            }
        )
        .onDisappear {
            cancelPreviewTask()
        }
        .accessibilityIdentifier("overview-artifacts-sheet")
    }
}

struct OverviewWorkItemsSheet: View {
    let sessionId: String
    let hostId: String?
    let authContextKey: String
    let isExpired: Bool
    let canMutate: Bool
    let repository: (any SessionWorkItemsRepository)?
    let viewModel: SessionWorkItemsViewModel
    @Binding var destination: SessionWorkItemsDestination?
    let onItemsChanged: ([SessionWorkItem]) -> Void
    let onClose: () -> Void

    var body: some View {
        NavigationStack {
            NaraSheet(title: "할 일", onClose: onClose) {
                SessionWorkItemsSectionView(
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: authContextKey,
                    isExpired: isExpired,
                    canMutate: canMutate,
                    initiallyExpanded: true,
                    repository: repository,
                    viewModel: viewModel,
                    onOpenDestination: { next in
                        destination = next
                    }
                )
                .padding(.top, AgentFlowSpace.u2)
            }
            #if os(iOS)
            .toolbar(.hidden, for: .navigationBar)
            #endif
            .navigationDestination(item: $destination) { next in
                SessionWorkItemsDestinationView(
                    destination: next,
                    viewModel: viewModel,
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: authContextKey,
                    isExpired: isExpired,
                    canMutate: canMutate,
                    repository: repository,
                    showsCancelButton: false,
                    onClose: { destination = nil }
                )
            }
        }
        .onChange(of: viewModel.items) { _, newItems in
            guard viewModel.matchesLoadedScope(sessionId: sessionId, hostId: hostId) else { return }
            onItemsChanged(newItems)
        }
        .accessibilityIdentifier("overview-work-items-sheet")
    }
}

struct OverviewDiffSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let files: [DiffFile]
    let projectId: String?
    let onOpenProjectDiff: ((String) -> Void)?
    let onClose: () -> Void

    @State private var expandedFileIds: Set<String> = []

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let totals = OverviewSummary.diffTotals(files)
        NaraSheet(title: "변경 파일", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if files.isEmpty {
                    EmptyStateCard(title: "변경된 파일이 없어요", detail: "이 대화에서 수정된 코드가 있으면 여기에 보여요.")
                } else {
                    NaraRow(
                        title: "전체 변경",
                        subtitle: "\(files.count)개 파일",
                        trailingText: OverviewSummary.diffTrailing(additions: totals.additions, deletions: totals.deletions)
                    ) {
                        Image(systemName: "arrow.left.arrow.right")
                            .foregroundStyle(palette.fg2)
                            .accessibilityHidden(true)
                    }
                    ForEach(files) { file in
                        let isExpanded = expandedFileIds.contains(file.id)
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            NaraRow(
                                title: file.path,
                                trailingText: OverviewSummary.diffTrailing(additions: file.additions, deletions: file.deletions),
                                action: {
                                    if isExpanded {
                                        expandedFileIds.remove(file.id)
                                    } else {
                                        expandedFileIds.insert(file.id)
                                    }
                                }
                            ) {
                                Image(systemName: isExpanded ? "chevron.down" : "chevron.right")
                                    .foregroundStyle(palette.fg3)
                                    .accessibilityHidden(true)
                            }
                            if isExpanded {
                                ScrollView(.horizontal, showsIndicators: false) {
                                    VStack(alignment: .leading, spacing: 0) {
                                        ForEach(file.lines) { line in
                                            Text(verbatim: linePrefix(line.kind) + line.text)
                                                .font(AgentFlowFont.monoXxs)
                                                .foregroundStyle(lineColor(line.kind, palette: palette))
                                                .frame(maxWidth: .infinity, alignment: .leading)
                                        }
                                    }
                                    .padding(AgentFlowSpace.u2)
                                }
                                .background(
                                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                        .fill(palette.s1)
                                )
                            }
                        }
                    }
                }
                if let projectId, !projectId.isEmpty, let onOpenProjectDiff {
                    Button("프로젝트 변경 파일 열기") {
                        onOpenProjectDiff(projectId)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityIdentifier("overview-open-project-diff-button")
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-diff-sheet")
    }

    private func linePrefix(_ kind: DiffHunkLine.Kind) -> String {
        switch kind {
        case .addition: return "+ "
        case .deletion: return "− "
        case .context: return "  "
        }
    }

    private func lineColor(_ kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .addition: return palette.diffAdd
        case .deletion: return palette.diffDel
        case .context: return palette.fg2
        }
    }
}

struct OverviewGitHubLinksSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.openURL) private var openURL
    let links: SessionGitHubLinks
    let projectId: String?
    let onOpenProjectDiff: ((String) -> Void)?
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(title: "이슈 · PR", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if links.linkedCount == 0 {
                    EmptyStateCard(title: "연결된 이슈나 PR이 없어요", detail: "이 대화에 연결된 GitHub 항목이 여기에 보여요.")
                } else {
                    if let issue = links.linkedIssue {
                        let issueURL = OverviewSummary.safeOpenURL(issue.url)
                        NaraRow(
                            title: issue.title?.isEmpty == false ? issue.title! : "이슈 #\(issue.number)",
                            subtitle: "#\(issue.number)",
                            trailingText: issueURL != nil ? "열기" : nil,
                            action: issueURL.map { url in { openURL(url) } }
                        ) {
                            Image(systemName: "circle.dotted")
                                .foregroundStyle(palette.fg2)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("overview-github-issue-row")
                    }
                    if let pr = links.linkedPr {
                        let prURL = OverviewSummary.safeOpenURL(pr.url)
                        let branchText = [pr.headBranch, pr.baseBranch]
                            .compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
                            .filter { !$0.isEmpty }
                            .joined(separator: " → ")
                        NaraRow(
                            title: pr.title,
                            subtitle: branchText.isEmpty ? "#\(pr.number)" : "#\(pr.number) · \(branchText)",
                            trailingText: pr.state,
                            action: prURL.map { url in { openURL(url) } }
                        ) {
                            Image(systemName: "arrow.triangle.pull")
                                .foregroundStyle(palette.fg2)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("overview-github-pr-row")
                    }
                }
                if let projectId, !projectId.isEmpty, let onOpenProjectDiff {
                    Button("GitHub · PR 상세 보기") {
                        onOpenProjectDiff(projectId)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityIdentifier("overview-open-project-github-button")
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-github-sheet")
    }
}

struct OverviewSchedulesSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let snapshot: SessionSchedulesSnapshot
    var loadError: String? = nil
    let workspace: WorkspaceClient?
    let canMutate: Bool
    let onReload: () async -> Void
    let onClose: () -> Void

    @State private var busyId: String?
    @State private var statusMessage: String?
    @State private var statusTone: NaraNoteTone = .neutral

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(title: "스레드 자동화", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let loadError, !loadError.isEmpty {
                    NaraNote(
                        message: "예약 정보를 불러오지 못했어요",
                        reason: loadError,
                        tone: .failed,
                        actionTitle: "다시 시도",
                        actionIdentifier: "overview-schedules-retry-button",
                        onAction: {
                            Task { await onReload() }
                        }
                    )
                    .accessibilityIdentifier("overview-schedules-load-error")
                }
                if let statusMessage, !statusMessage.isEmpty {
                    NaraNote(message: statusMessage, tone: statusTone)
                        .accessibilityIdentifier("overview-schedules-status-note")
                }
                if !snapshot.isSupported {
                    EmptyStateCard(
                        title: "이 서버에서는 예약을 지원하지 않아요",
                        detail: "서버를 업데이트하면 이 대화의 반복 예약을 관리할 수 있어요."
                    )
                } else if !snapshot.automationsEnabled {
                    NaraNote(
                        message: "자동화가 일시중지되어 있어요",
                        reason: "컴퓨터 설정에서 자동화를 다시 켜면 예정된 회차가 실행돼요.",
                        tone: .neutral
                    )
                }
                if snapshot.isSupported && snapshot.drafts.isEmpty && snapshot.schedules.isEmpty && (loadError?.isEmpty ?? true) {
                    EmptyStateCard(
                        title: "이 대화에 등록된 예약이 없어요",
                        detail: "대화에서 반복 작업을 요청하면 확인 초안이 여기에 표시돼요."
                    )
                } else if snapshot.isSupported {
                    ForEach(snapshot.drafts) { draft in
                        draftCard(draft, palette: palette)
                    }
                    VStack(spacing: 0) {
                        ForEach(Array(snapshot.schedules.enumerated()), id: \.element.id) { index, item in
                            if index > 0 {
                                Rectangle()
                                    .fill(palette.line)
                                    .frame(height: AgentFlowBorder.hairline)
                            }
                            scheduleCard(item, palette: palette)
                        }
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-schedules-sheet")
    }

    private func draftCard(_ draft: SessionScheduleDraft, palette: AgentFlowPalette) -> some View {
        let isBusy = busyId == draft.id
        let scheduleTimeZone = draft.timing?.resolvedTimeZone ?? .current
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(verbatim: draft.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Text(draft.state == "needs_input" ? "조건 필요" : "확인 전")
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(draft.state == "needs_input" ? palette.running : palette.fg3)
            }
            if !draft.promptMd.isEmpty {
                Text(verbatim: draft.promptMd)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let timing = draft.timing {
                let tz = timing.timezone.map { " · \($0)" } ?? ""
                Text(verbatim: "\(timing.summaryKo)\(tz)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            if !draft.nextRunsMs.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("다음 실행 \(draft.nextRunsMs.count)회")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        ForEach(draft.nextRunsMs, id: \.self) { runMs in
                            Text(verbatim: SessionSchedulesSnapshot.formatRunTimeMs(runMs, timeZone: scheduleTimeZone))
                                .font(AgentFlowFont.xxs.monospacedDigit())
                                .foregroundStyle(palette.fg)
                                .padding(.horizontal, AgentFlowSpace.u2)
                                .padding(.vertical, AgentFlowSpace.u0_5)
                                .background(Capsule(style: .continuous).fill(palette.s2))
                        }
                    }
                }
            }
            if let autonomy = draft.autonomy, !autonomy.isEmpty {
                Text("실행 권한 · \(autonomy). 승인이 필요한 요청은 거절해요.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            }
            if canMutate && snapshot.canManage, let workspace {
                HStack(spacing: AgentFlowSpace.u3) {
                    Button("취소") {
                        runAction(id: draft.id) {
                            try await workspace.cancelSessionScheduleDraft(
                                sessionId: draft.sessionId,
                                draftId: draft.id,
                                expectedRevision: draft.revision
                            )
                            return nil
                        }
                    }
                    .buttonStyle(.plain)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(palette.fg2)
                    .disabled(isBusy)
                    .accessibilityIdentifier("overview-schedule-draft-cancel-\(draft.id)")

                    Spacer(minLength: 0)

                    if draft.isReadyToConfirm {
                        Button("확인 후 켜기") {
                            runAction(id: draft.id) {
                                try await workspace.confirmSessionScheduleDraft(
                                    sessionId: draft.sessionId,
                                    draft: draft
                                )
                                return nil
                            }
                        }
                        .buttonStyle(.plain)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.running)
                        .disabled(isBusy)
                        .accessibilityIdentifier("overview-schedule-draft-confirm-\(draft.id)")
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).fill(palette.s1))
    }

    private func scheduleCard(_ item: SessionScheduleItem, palette: AgentFlowPalette) -> some View {
        let isBusy = busyId == item.id
        let scheduleTimeZone = item.timing?.resolvedTimeZone ?? .current
        let nextLabel = item.nextRunsMs.first.map {
            "다음 \(SessionSchedulesSnapshot.formatRunTimeMs($0, timeZone: scheduleTimeZone))"
        }
        let timingLine = [item.timing?.summaryKo, item.timing?.timezone, item.isActive ? nextLabel : "꺼짐"]
            .compactMap { value -> String? in
                guard let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
                    return nil
                }
                return trimmed
            }
            .joined(separator: " · ")
        let globalPauseReasonCodes: Set<String> = ["automations_disabled", "global_paused", "paused", "host_boot_hold"]
        let lastRunInfo: (text: String, isError: Bool)? = {
            guard let lastRun = item.lastRun else { return nil }
            let rawReason = (lastRun.reason ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let suppressesRepeatedGlobalReason = !snapshot.automationsEnabled && globalPauseReasonCodes.contains(rawReason)
            let reasonSuffix = suppressesRepeatedGlobalReason
                ? ""
                : (SessionScheduleReasonCopy.shortLabelKo(for: lastRun.reason).map { " · \($0)" } ?? "")
            if lastRun.isSkipped {
                return ("최근 실행 건너뜀\(reasonSuffix)", false)
            }
            if lastRun.isRejectedOrHeld {
                return ("최근 실행 거절됨\(reasonSuffix)", true)
            }
            if lastRun.isFailure {
                return ("최근 실행 실패\(reasonSuffix)", true)
            }
            return nil
        }()
        let rowModel = NaraThreadScheduleRowModel(
            id: item.id,
            name: item.title,
            statusLabel: item.isActive ? "활성" : "일시정지",
            statusTone: item.isActive ? .done : .idle,
            timingSummary: timingLine.isEmpty ? nil : timingLine,
            lastRunResult: lastRunInfo?.text,
            lastRunIsError: lastRunInfo?.isError ?? false,
            isEnabled: item.isActive,
            canEdit: false,
            canRunNow: canMutate && workspace != nil && item.canRunNow,
            canToggle: canMutate && workspace != nil && (item.canPause || item.canResume),
            isBusy: isBusy
        )
        return NaraThreadScheduleRowView(
            model: rowModel,
            onRunNow: (canMutate && item.canRunNow && workspace != nil) ? {
                guard let workspace else { return }
                runAction(id: item.id) {
                    let result = try await workspace.runSessionScheduleNow(
                        sessionId: item.sessionId,
                        scheduleId: item.id,
                        expectedRevision: item.revision
                    )
                    if let run = result.run {
                        if run.isRejectedOrHeld {
                            return (SessionScheduleReasonCopy.rejectedMessageKo(reason: run.reason), .failed)
                        }
                        if run.isSkipped {
                            return (SessionScheduleReasonCopy.skippedMessageKo(reason: run.reason), .neutral)
                        }
                    }
                    return (
                        result.idempotentReplay ? "이미 실행 요청이 접수됐어요." : "지금 실행을 시작했어요.",
                        .neutral
                    )
                }
            } : nil,
            onToggle: (canMutate && (item.canPause || item.canResume) && workspace != nil) ? { nextEnabled in
                guard let workspace else { return }
                if nextEnabled && item.canResume {
                    runAction(id: item.id) {
                        try await workspace.resumeSessionSchedule(
                            sessionId: item.sessionId,
                            scheduleId: item.id,
                            expectedRevision: item.revision
                        )
                        return nil
                    }
                } else if !nextEnabled && item.canPause {
                    runAction(id: item.id) {
                        try await workspace.pauseSessionSchedule(
                            sessionId: item.sessionId,
                            scheduleId: item.id,
                            expectedRevision: item.revision
                        )
                        return nil
                    }
                }
            } : nil
        )
    }

    private func runAction(id: String, operation: @escaping () async throws -> (String, NaraNoteTone)?) {
        guard busyId == nil else { return }
        busyId = id
        statusMessage = nil
        statusTone = .neutral
        Task {
            defer { busyId = nil }
            do {
                if let outcome = try await operation() {
                    statusMessage = outcome.0
                    statusTone = outcome.1
                }
                await onReload()
            } catch {
                statusMessage = UserFacingCopy.errorMessageKo(error)
                statusTone = .failed
                await onReload()
            }
        }
    }
}

struct OverviewAgentsSheet: View {
    static func resolveStoppableControlItemId(
        for agent: SessionAgentItem,
        activeSessionId: String,
        sessionState: ProjectSessionState,
        fallbackProvider: String?,
        providers: ProviderDirectory,
        sessionScope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        connectionAllowsControl: Bool,
        parentTurnActive: Bool
    ) -> String? {
        guard sessionState.sessionId == activeSessionId,
              case .teammate(let targetSid, let threadId, let turnId, let itemId) = agent.target,
              targetSid == activeSessionId else {
            return nil
        }
        let providerKey = agent.provider ?? fallbackProvider
        guard providers.entry(providerKey)?.subagentStop != false else {
            return nil
        }
        guard let matchedId = SessionAgentTargetResolver.resolveTeammateSubagentId(
            targetItemId: itemId,
            targetTurnId: turnId,
            targetThreadId: threadId,
            in: sessionState.observedSubagents
        ),
              let child = sessionState.observedSubagents.first(where: { $0.id == matchedId }),
              child.effectiveControlId != nil,
              sessionState.canStopSubagent(
                child,
                sessionScope: sessionScope,
                estopActive: estopActive,
                hostMode: hostMode,
                connectionAllowsControl: connectionAllowsControl,
                parentTurnActive: parentTurnActive
              ) else {
            return nil
        }
        return child.id
    }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let agentsModel: SessionAgentsViewModel
    let isAvailableNow: @MainActor () -> Bool
    let isOffline: Bool
    let sessionId: String
    let hostId: String?
    let authContextKey: String?
    let workspace: WorkspaceClient?
    var canMutate: Bool = false
    var resolveStoppableControlItemId: ((SessionAgentItem) -> String?)? = nil
    var onStopSubagentItemId: ((String) -> Void)? = nil
    var onSendInstruction: ((SessionAgentItem, String) async throws -> Void)? = nil
    var onUnauthorized: (@MainActor () -> Void)? = nil
    var onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    var onSelectTarget: ((SessionAgentTarget) -> Void)? = nil
    let onClose: () -> Void
    @State private var selectedAgentKey: String?
    @State private var instructionDraft = ""
    @State private var isSendingInstruction = false
    @State private var instructionFeedback: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let matchingPage = agentsModel.matchingPage
        let items = agentsModel.items
        let selectedAgent = selectedAgentKey.flatMap { key in items.first { $0.key == key } }
        let titleByKey = Dictionary(items.map { ($0.key, $0.title) }, uniquingKeysWith: { first, _ in first })
        let activeBadge = matchingPage?.scopeCountBadge(for: .active, loadedItemsCount: items.count)
        let pastBadge = matchingPage?.scopeCountBadge(for: .past, loadedItemsCount: items.count)
        let activeLabel = activeBadge.map { "작업 중 (\($0))" } ?? "작업 중"
        let pastLabel = pastBadge.map { "이전 실행 (\($0))" } ?? "이전 실행"
        let canRefresh = isAvailableNow()
            && !agentsModel.isCapabilityUnavailable
            && !agentsModel.isUnauthorized
            && !isOffline
            && !agentsModel.isLoading
            && !agentsModel.isLoadingMore

        NaraSheet(
            title: selectedAgent == nil ? "작업 중인 에이전트" : "작업 상세",
            onClose: onClose,
            showsHeader: false,
            header: {
                NaraHead(
                    title: selectedAgent == nil ? "작업 중인 에이전트" : (selectedAgent?.title ?? "작업 상세"),
                    leading: selectedAgent == nil ? nil : NaraHeadAction(
                        id: "overview-agent-detail-back",
                        systemImage: "chevron.left",
                        label: NaraCopy.backAction,
                        action: {
                            selectedAgentKey = nil
                            instructionDraft = ""
                            instructionFeedback = nil
                        }
                    ),
                    actions: [
                        NaraHeadAction(
                            id: "nara-sheet-close",
                            systemImage: "xmark",
                            label: NaraCopy.closeAction,
                            action: onClose
                        )
                    ]
                )
            }
        ) {
            if let agent = selectedAgent {
                liveAgentDetailView(agent, parentTitle: agent.parentKey.flatMap { titleByKey[$0] }, palette: palette)
                    .padding(.top, AgentFlowSpace.u2)
            } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Picker(
                        "에이전트 상태",
                        selection: Binding(
                            get: { agentsModel.selectedScope },
                            set: { nextScope in
                                Task {
                                    await agentsModel.selectScope(
                                        nextScope,
                                        sessionId: sessionId,
                                        hostId: hostId,
                                        authContextKey: authContextKey,
                                        isAvailableNow: isAvailableNow,
                                        isOffline: isOffline,
                                        workspace: workspace,
                                        onUnauthorized: onUnauthorized,
                                        onCapabilityUnavailable: onCapabilityUnavailable
                                    )
                                }
                            }
                        )
                    ) {
                        Text(activeLabel).tag(SessionAgentsScope.active)
                        Text(pastLabel).tag(SessionAgentsScope.past)
                    }
                    .pickerStyle(.segmented)
                    .accessibilityIdentifier("overview-agents-filter")

                    Button("새로고침") {
                        Task {
                            await agentsModel.loadInitial(
                                sessionId: sessionId,
                                hostId: hostId,
                                authContextKey: authContextKey,
                                scope: agentsModel.selectedScope,
                                isAvailableNow: isAvailableNow,
                                isOffline: isOffline,
                                workspace: workspace,
                                onUnauthorized: onUnauthorized,
                                onCapabilityUnavailable: onCapabilityUnavailable
                            )
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(!canRefresh)
                    .accessibilityIdentifier("overview-agents-refresh")
                }

                if let summaryLine = matchingPage?.summaryCountsLineKo {
                    Text(verbatim: summaryLine)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("overview-agents-summary-counts")
                }

                if let matchingPage, matchingPage.isCountUnobservable {
                    NaraNote(
                        message: "확인할 수 없음",
                        reason: matchingPage.unobservableBannerReasonKo,
                        tone: .neutral
                    )
                    .accessibilityIdentifier("overview-agents-unobservable-note")
                }

                if let staleNotice = agentsModel.staleReloadNotice, !staleNotice.isEmpty {
                    NaraNote(
                        message: staleNotice,
                        tone: .neutral
                    )
                    .accessibilityIdentifier("overview-agents-stale-notice")
                }

                if let errorMessage = agentsModel.errorMessage {
                    let allowRetry = !agentsModel.isCapabilityUnavailable
                        && !agentsModel.isUnauthorized
                        && isAvailableNow()
                        && !isOffline
                    NaraNote(
                        message: "에이전트 목록을 불러오지 못했어요",
                        reason: errorMessage,
                        tone: .failed,
                        actionTitle: allowRetry ? NaraCopy.retryAction : nil,
                        actionIdentifier: allowRetry ? "overview-agents-retry" : nil,
                        onAction: allowRetry ? {
                            Task {
                                await agentsModel.loadInitial(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: authContextKey,
                                    scope: agentsModel.selectedScope,
                                    isAvailableNow: isAvailableNow,
                                    isOffline: isOffline,
                                    workspace: workspace,
                                    onUnauthorized: onUnauthorized,
                                    onCapabilityUnavailable: onCapabilityUnavailable
                                )
                            }
                        } : nil
                    )
                    .accessibilityIdentifier("overview-agents-error")
                }

                if agentsModel.isLoading && items.isEmpty {
                    ProgressView("에이전트 상태를 확인하는 중…")
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("overview-agents-loading")
                } else if agentsModel.isUnqueriedForCurrentScope {
                    let reason = isOffline
                        ? "연결이 끊겨 에이전트 상태를 확인하지 못했어요. 다시 연결되면 새로고침해 주세요."
                        : "아직 에이전트 상태를 확인하지 못했어요. 새로고침해서 다시 확인해 주세요."
                    NaraNote(
                        message: "확인할 수 없음",
                        reason: reason,
                        tone: .neutral,
                        actionTitle: canRefresh ? "새로고침" : nil,
                        actionIdentifier: canRefresh ? "overview-agents-unqueried-refresh" : nil,
                        onAction: canRefresh ? {
                            Task {
                                await agentsModel.loadInitial(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: authContextKey,
                                    scope: agentsModel.selectedScope,
                                    isAvailableNow: isAvailableNow,
                                    isOffline: isOffline,
                                    workspace: workspace,
                                    onUnauthorized: onUnauthorized,
                                    onCapabilityUnavailable: onCapabilityUnavailable
                                )
                            }
                        } : nil
                    )
                    .accessibilityIdentifier("overview-agents-unqueried-note")
                } else if items.isEmpty && agentsModel.errorMessage == nil {
                    if matchingPage?.isCountUnobservable == true {
                        NaraNote(
                            message: "확인할 수 없음",
                            reason: "표시할 에이전트를 확인할 수 없어요.",
                            tone: .neutral
                        )
                        .accessibilityIdentifier("overview-agents-unobservable-empty")
                    } else {
                        EmptyStateCard(
                            title: agentsModel.selectedScope == .active
                                ? "작업 중인 에이전트가 없어요"
                                : "이전 실행 기록이 없어요",
                            detail: "이 대화에서 에이전트가 실행되면 여기에 모여요."
                        )
                        .accessibilityIdentifier("overview-agents-empty")
                    }
                } else {
                    ForEach(items) { item in
                        serverAgentRow(
                            item,
                            parentTitle: item.parentKey.flatMap { titleByKey[$0] },
                            palette: palette
                        )
                    }
                    if let nextCursor = agentsModel.currentNextCursor, !nextCursor.isEmpty {
                        if !items.isEmpty {
                            Text(verbatim: "\(items.count)+건 표시 중 · 다음 페이지가 더 있어요")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .accessibilityIdentifier("overview-agents-pagination-count")
                        }
                        Button(agentsModel.isLoadingMore ? "불러오는 중…" : "더 보기") {
                            Task {
                                await agentsModel.loadMore(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: authContextKey,
                                    isAvailableNow: isAvailableNow,
                                    isOffline: isOffline,
                                    workspace: workspace,
                                    onUnauthorized: onUnauthorized,
                                    onCapabilityUnavailable: onCapabilityUnavailable
                                )
                            }
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(agentsModel.isLoadingMore || isOffline || !isAvailableNow())
                        .accessibilityIdentifier("overview-agents-load-more")
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
            }
        }
        .task(id: "\(sessionId)|\(hostId ?? "offline")|\(authContextKey ?? "none")") {
            if agentsModel.matchingPage == nil && !agentsModel.isLoading {
                await agentsModel.loadInitial(
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: authContextKey,
                    scope: agentsModel.selectedScope,
                    isAvailableNow: isAvailableNow,
                    isOffline: isOffline,
                    workspace: workspace,
                    onUnauthorized: onUnauthorized,
                    onCapabilityUnavailable: onCapabilityUnavailable
                )
            }
        }
        .accessibilityIdentifier("overview-agents-sheet")
    }

    @ViewBuilder
    private func serverAgentRow(
        _ item: SessionAgentItem,
        parentTitle: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let parentLabel = item.parentLabelKo(parentTitle: parentTitle)
        let timeRange = item.formattedTimeRange()
        let conciseMeta: String? = {
            var parts: [String] = [item.kindLabelKo]
            if let role = item.role { parts.append(role) }
            if let attempt = item.attempt { parts.append("\(attempt)차 시도") }
            if let model = item.model {
                parts.append(model)
            } else if let provider = item.provider {
                parts.append(provider)
            }
            if let accountLabel = item.accountLabel, AccountNameRules.isSafeDisplayName(accountLabel) {
                parts.append(accountLabel)
            }
            return parts.isEmpty ? nil : parts.joined(separator: " · ")
        }()
        let detailLine: String? = {
            let parts = [item.reasonLabelKo, item.detail].compactMap { $0 }
            return parts.isEmpty ? nil : parts.joined(separator: " · ")
        }()
        let rowState: NaraRowState = {
            switch item.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "failed": return .failed
            case "done": return .done
            case "waiting", "blocked", "unconfirmed": return .waiting
            default: return .normal
            }
        }()
        let botState: BotCharacterState = {
            switch item.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
            case "running", "waiting": return .working
            case "failed", "blocked": return .blocked
            case "cancelled", "canceled": return .cancelled
            default: return .idle
            }
        }()
        let action: (() -> Void)? = {
            {
                selectedAgentKey = item.key
                instructionDraft = ""
                instructionFeedback = nil
            }
        }()
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            if let parentLabel {
                Text(verbatim: parentLabel)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .padding(.horizontal, AgentFlowSpace.u1)
                    .accessibilityIdentifier("overview-agent-parent-\(item.key)")
            }
            NaraRow(
                title: item.title,
                subtitle: conciseMeta,
                trailingText: item.statusLabelKo,
                state: rowState,
                action: action
            ) {
                BotCharacterView(
                    seed: item.key,
                    state: botState,
                    size: AgentFlowComponentSize.iconLg + AgentFlowSpace.u2,
                    groundColor: palette.s1
                )
            }
            if timeRange != nil || detailLine != nil || item.isUnobservedChildren {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    if let timeRange {
                        Text(verbatim: timeRange)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("overview-agent-time-\(item.key)")
                    }
                    if let detailLine {
                        Text(verbatim: detailLine)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if item.isUnobservedChildren {
                        Text("팀원 확인할 수 없음")
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .accessibilityIdentifier("overview-agent-unobserved-\(item.key)")
                    }
                }
                .padding(.leading, AgentFlowSpace.u9)
                .padding(.trailing, AgentFlowSpace.u2)
            }
        }
        .padding(.leading, parentLabel != nil ? AgentFlowSpace.u4 : 0)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("overview-agent-\(item.key)")
    }

    @ViewBuilder
    private func liveAgentDetailView(
        _ item: SessionAgentItem,
        parentTitle: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let normalizedStatus = item.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let isRunning = normalizedStatus == "running" || normalizedStatus == "waiting"
        let botState: BotCharacterState = {
            switch normalizedStatus {
            case "running", "waiting": return .working
            case "failed", "blocked": return .blocked
            case "cancelled", "canceled": return .cancelled
            default: return .idle
            }
        }()
        let stoppableControlItemId = (canMutate && !isOffline && isRunning)
            ? resolveStoppableControlItemId?(item)
            : nil
        let canOpenFull = item.target?.isNavigable == true && onSelectTarget != nil
        let canSendDirective = canMutate && !isOffline && onSendInstruction != nil && (item.target?.isNavigable == true)
        let logShape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2_5) {
                BotCharacterView(
                    seed: item.key,
                    state: botState,
                    size: AgentFlowComponentSize.avatarMd,
                    groundColor: palette.sheetBg
                )
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(verbatim: item.title)
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text(verbatim: item.statusLabelKo)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(isRunning ? palette.running : palette.fg3)
                        if let timeRange = item.formattedTimeRange() {
                            Text(verbatim: "· \(timeRange)")
                                .font(AgentFlowFont.xxs.monospacedDigit())
                                .foregroundStyle(palette.fg3)
                        }
                    }
                }
                Spacer(minLength: AgentFlowSpace.u2)
                if let controlItemId = stoppableControlItemId, let onStopSubagentItemId {
                    Button {
                        onStopSubagentItemId(controlItemId)
                    } label: {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(item.title) 중지")
                    .accessibilityIdentifier("overview-agent-detail-stop-\(item.key)")
                }
            }

            if let parentLabel = item.parentLabelKo(parentTitle: parentTitle) {
                Text(verbatim: parentLabel)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
            }

            if canOpenFull, let target = item.target {
                Button("전체 열기") {
                    onSelectTarget?(target)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("overview-agent-detail-open-full-\(item.key)")
            }

            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                Text("라이브 로그")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                let logLines = [
                    item.kindLabelKo,
                    item.role,
                    item.model ?? item.provider,
                    item.reasonLabelKo,
                    item.detail
                ].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
                Text(verbatim: logLines.isEmpty ? "실시간 기록을 기다리고 있어요." : logLines.joined(separator: "\n"))
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u2_5)
                    .background(logShape.fill(palette.s1))
                    .overlay(logShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }
            .accessibilityIdentifier("overview-agent-detail-live-log")

            if let instructionFeedback, !instructionFeedback.isEmpty {
                NaraNote(message: instructionFeedback, tone: .neutral)
            }

            if canSendDirective {
                HStack(spacing: AgentFlowSpace.u2) {
                    TextField("지시 입력", text: $instructionDraft, axis: .vertical)
                        .font(AgentFlowFont.ui)
                        .lineLimit(1...3)
                        .padding(.horizontal, AgentFlowSpace.u2_5)
                        .padding(.vertical, AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s1)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                        .disabled(isSendingInstruction)
                        .accessibilityIdentifier("overview-agent-detail-instruction-input")
                    Button(isSendingInstruction ? "전송 중" : "보내기") {
                        let draft = instructionDraft.trimmingCharacters(in: .whitespacesAndNewlines)
                        guard !draft.isEmpty, !isSendingInstruction else { return }
                        isSendingInstruction = true
                        instructionFeedback = nil
                        Task {
                            defer { isSendingInstruction = false }
                            do {
                                try await onSendInstruction?(item, draft)
                                instructionDraft = ""
                                instructionFeedback = "지시를 보냈어요."
                            } catch {
                                instructionFeedback = UserFacingCopy.errorMessageKo(error)
                            }
                        }
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                    .disabled(isSendingInstruction || instructionDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                    .accessibilityIdentifier("overview-agent-detail-instruction-send")
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("overview-agent-live-detail-\(item.key)")
    }
}

struct OverviewServersSheet: View {
    let servers: [HostLocalServer]
    let currentProjectId: String?
    let onOpenLiveSurface: (() -> Void)?
    let onClose: () -> Void

    var body: some View {
        NaraSheet(title: "실행 중인 서버", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if servers.isEmpty {
                    EmptyStateCard(
                        title: "실행 중인 서버가 없어요",
                        detail: "연결된 컴퓨터에서 개발 서버가 열리면 여기에 표시돼요."
                    )
                } else {
                    HostServersSectionView(
                        servers: servers,
                        currentProjectId: currentProjectId,
                        onOpenLiveSurface: onOpenLiveSurface
                    )
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-servers-sheet")
    }
}

struct OverviewBackgroundSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let isSessionActive: Bool
    let completionChecks: [CompletionCheck]
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(title: "백그라운드 작업", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if completionChecks.isEmpty && !isSessionActive {
                    EmptyStateCard(
                        title: "실행 중인 백그라운드 작업이 없어요",
                        detail: "테스트나 검증 작업이 돌아가면 여기에 표시돼요."
                    )
                } else {
                    if isSessionActive {
                        NaraRow(title: "대화 응답 생성", trailingText: "실행 중") {
                            Image(systemName: "waveform.path.ecg")
                                .foregroundStyle(palette.running)
                                .accessibilityHidden(true)
                        }
                    }
                    ForEach(completionChecks) { check in
                        let presentation = CompletionCheckPresentation(check)
                        let isFailed = presentation.tone == .failed
                        let isDone = presentation.tone == .done
                        NaraRow(
                            title: presentation.title,
                            subtitle: presentation.detail,
                            trailingText: presentation.badge,
                            state: isDone ? .done : (isFailed ? .failed : .normal)
                        ) {
                            Image(systemName: isDone ? "checkmark.circle.fill" : (isFailed ? "exclamationmark.triangle" : "waveform.path.ecg"))
                                .foregroundStyle(isDone ? palette.done : (isFailed ? palette.failed : palette.running))
                                .accessibilityHidden(true)
                        }
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .accessibilityIdentifier("overview-background-sheet")
    }
}

struct OverviewContinuitySheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    let onOpenHostSwitcher: (() -> Void)?
    let onClose: () -> Void
    @State private var switchingProfileId: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = connection.state
        NaraSheet(title: "다른 기기에서 이어보기", onClose: onClose) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let error = state.profileActionError, !error.isEmpty {
                    NaraNote(message: "기기를 전환하지 못했어요", reason: error, tone: .failed)
                }
                if state.profiles.isEmpty {
                    EmptyStateCard(
                        title: "연결된 기기가 없어요",
                        detail: "다른 컴퓨터나 기기를 연결하면 이 대화를 바로 이어서 볼 수 있어요."
                    )
                } else {
                    ForEach(state.profiles) { profile in
                        let isActive = state.activeProfile?.id == profile.id
                        let isSwitching = state.profileAction == .select(profile.id)
                        let rowAction: (() -> Void)? = if !isActive && state.canChangeProfiles {
                            {
                                switchingProfileId = profile.id
                                connection.send(.selectProfile(profile.id))
                            }
                        } else if isActive {
                            onOpenHostSwitcher
                        } else {
                            nil
                        }
                        NaraRow(
                            title: profile.label,
                            subtitle: profile.transport == .loopback ? "로컬" : "원격",
                            trailingText: isActive ? "연결됨" : (isSwitching ? "전환 중…" : "전환"),
                            state: isActive ? .selected : .normal,
                            action: rowAction
                        ) {
                            Image(systemName: isActive ? "desktopcomputer" : "iphone.and.arrow.forward")
                                .foregroundStyle(isActive ? palette.done : palette.fg2)
                                .accessibilityHidden(true)
                        }
                        .accessibilityIdentifier("overview-continuity-profile-\(profile.id)")
                    }
                }
                if let onOpenHostSwitcher {
                    Button("실행 컴퓨터 전환") {
                        onOpenHostSwitcher()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityIdentifier("overview-continuity-host-switcher-button")
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .onChange(of: state.profileAction) { _, newAction in
            guard newAction == nil, let targetId = switchingProfileId else { return }
            switchingProfileId = nil
            if state.activeProfile?.id == targetId && (state.profileActionError?.isEmpty ?? true) {
                onClose()
            }
        }
        .accessibilityIdentifier("overview-continuity-sheet")
    }
}
