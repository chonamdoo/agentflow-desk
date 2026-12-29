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

    package init(
        fetchFlow: @escaping @Sendable () async throws -> SessionFlowSnapshot,
        fetchArtifacts: @escaping @Sendable () async throws -> [SessionArtifact],
        fetchWorkItems: @escaping @Sendable () async throws -> [SessionWorkItem],
        fetchDiff: @escaping @Sendable () async throws -> [DiffFile],
        fetchGitHub: @escaping @Sendable () async throws -> SessionGitHubLinks
    ) {
        self.fetchFlow = fetchFlow
        self.fetchArtifacts = fetchArtifacts
        self.fetchWorkItems = fetchWorkItems
        self.fetchDiff = fetchDiff
        self.fetchGitHub = fetchGitHub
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
    public private(set) var isLoading = false
    public private(set) var loadError: String?
    public let liveSurfaceModel = LiveSurfaceMirrorViewModel()

    private var activeSessionId: String?
    private var activeHostId: String?
    private var loadGeneration: UInt64 = 0

    public init() {}

    public var workItemCounts: (done: Int, total: Int) {
        OverviewSummary.workItemsCounts(workItems)
    }

    public var diffTotals: (additions: Int, deletions: Int) {
        OverviewSummary.diffTotals(diffFiles)
    }

    public func reset(sessionId: String?, hostId: String?) {
        loadGeneration &+= 1
        activeSessionId = sessionId
        activeHostId = hostId
        flow = .empty(sessionId: sessionId ?? "")
        artifacts = []
        workItems = []
        diffFiles = []
        githubLinks = SessionGitHubLinks(linkedPr: nil, linkedIssue: nil)
        loadError = nil
        isLoading = false
        liveSurfaceModel.close()
    }

    package func refresh(
        sessionId: String,
        projectId: String?,
        hostId: String?,
        authContextKey: String,
        scope: MobileScope?,
        workspace: WorkspaceClient?,
        liveSurfaceCapabilities: LiveSurfaceCapabilities?
    ) async {
        if activeSessionId != sessionId || activeHostId != hostId {
            reset(sessionId: sessionId, hostId: hostId)
        }
        guard let workspace, let hostId, !hostId.isEmpty else {
            isLoading = false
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
            fetchGitHub: { try await workspace.fetchSessionGitHubLinks(sessionId: sessionId, projectId: resolvedProjectId) }
        )

        async let liveSurfaceTask: Void = liveSurfaceModel.load(
            sessionId: sessionId,
            contextKey: authContextKey,
            scope: scope,
            capabilities: liveSurfaceCapabilities,
            client: liveSurfaceClient
        )
        await applyRefresh(sessionId: sessionId, hostId: hostId, generation: gen, fetchers: fetchers)
        await liveSurfaceTask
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
        async let flowTask = Self.capture(fetchers.fetchFlow)
        async let artifactsTask = Self.capture(fetchers.fetchArtifacts)
        async let workItemsTask = Self.capture(fetchers.fetchWorkItems)
        async let diffTask = Self.capture(fetchers.fetchDiff)
        async let githubTask = Self.capture(fetchers.fetchGitHub)

        let (flowResult, artifactsResult, workItemsResult, diffResult, githubResult) = await (
            flowTask,
            artifactsTask,
            workItemsTask,
            diffTask,
            githubTask
        )

        guard !Task.isCancelled, loadGeneration == generation, activeSessionId == sessionId, activeHostId == hostId else {
            if loadGeneration == generation {
                isLoading = false
            }
            return
        }

        var failedLabels: [String] = []
        var firstFailure: Error?
        var sawCancellation = false

        func recordFailure(label: String, error: Error) {
            if Self.isCancellationError(error) {
                sawCancellation = true
                return
            }
            failedLabels.append(label)
            if firstFailure == nil {
                firstFailure = error
            }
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
        case .failure(let error): recordFailure(label: "Diff", error: error)
        }
        switch githubResult {
        case .success(let value): githubLinks = value
        case .failure(let error): recordFailure(label: "이슈 · PR", error: error)
        }

        if let firstFailure {
            let sectionList = failedLabels.joined(separator: " · ")
            let detail = UserFacingCopy.errorMessageKo(firstFailure)
            loadError = "\(sectionList): \(detail)"
        } else if !sawCancellation {
            loadError = nil
        }
        isLoading = false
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

    public static func reportedLiveSurfaceCapabilities(_ capabilities: LiveSurfaceCapabilities) -> LiveSurfaceCapabilities? {
        capabilities.isReported ? capabilities : nil
    }
}

public enum OverviewSheetDestination: String, Identifiable, Sendable {
    case flowDetail = "overview-flow-detail"
    case artifacts = "overview-artifacts"
    case workItems = "overview-work-items"
    case diff = "overview-diff"
    case github = "overview-github"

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

    let title: String
    let model: OverviewPanelModel
    let stores: AppStores
    let activeSession: (projectId: String, projectName: String, sessionId: String, title: String)?
    let matchedSession: ProjectSessionSummary?
    let currentProjectId: String?
    let onClosePanel: () -> Void
    let onOpenHostSwitcher: () -> Void
    let onOpenProjectDiff: (String) -> Void

    @State private var activeSheet: OverviewSheetDestination?
    @State private var lastPresentedSheet: OverviewSheetDestination?
    @State private var workItemsViewModel = SessionWorkItemsViewModel()
    @State private var activeWorkItemsDestination: SessionWorkItemsDestination?
    @State private var refreshNonce = 0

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

    private var refreshTaskId: String {
        let hostId = stores.connection.state.activeProfile?.id ?? "offline"
        let sessionId = activeSession?.sessionId ?? "none"
        let gen = stores.connection.state.pairedGeneration
        let caps = stores.projects.state.serverCapabilities.liveSurface
        let capsKey = "\(caps.isReported ? 1 : 0):\(caps.surface ? 1 : 0):\(caps.android ? 1 : 0):\(caps.ios ? 1 : 0):\(caps.chrome ? 1 : 0):\(caps.remoteControl ? 1 : 0)"
        return "\(hostId):\(gen):\(sessionId):\(authContextKey):\(capsKey):\(refreshNonce)"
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
        let pendingApprovals = stores.inbox.state.approvals.count
        let runningSessionCount = stores.projects.state.projects.flatMap(\.sessions).filter { $0.isActiveTurn }.count
        let workCounts = model.workItemCounts
        let diffTotals = model.diffTotals
        let githubCount = model.githubLinks.linkedCount
        let liveDeviceName = model.liveSurfaceModel.activeDeviceName

        VStack(spacing: 0) {
            NaraHead(
                title: title,
                actions: [
                    NaraHeadAction(
                        id: "nara-right-panel-close",
                        systemImage: "xmark",
                        label: NaraCopy.closeAction,
                        action: onClosePanel
                    )
                ]
            )
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if let hostLine, !hostLine.isEmpty {
                        NaraRow(
                            title: hostLine,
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

                    HostServersSectionView(
                        servers: hostResourcesState.servers,
                        currentProjectId: currentProjectId,
                        onOpenLiveSurface: (activeSession != nil && (model.liveSurfaceModel.activeSurface != nil || model.liveSurfaceModel.canOpenDevices)) ? { openLiveSurface() } : nil
                    )

                    if let activeSession {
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
                            SectionHeading(text: "현재 대화")
                            NaraRow(
                                title: matchedSession?.title ?? activeSession.title,
                                subtitle: activeSession.projectName,
                                trailingText: matchedSession?.statusLabelKo,
                                state: matchedSession?.statusTone == .done ? .done : .normal
                            ) {
                                Image(systemName: "bubble.left")
                                    .foregroundStyle(palette.fg2)
                                    .accessibilityHidden(true)
                            }
                            if let modelName = matchedSession?.model, !modelName.isEmpty {
                                NaraRow(
                                    title: modelName,
                                    subtitle: matchedSession?.provider,
                                    state: .normal
                                ) {
                                    Image(systemName: "cpu")
                                        .foregroundStyle(palette.fg2)
                                        .accessibilityHidden(true)
                                }
                            }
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
                                title: "Diff",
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
                    }

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        SectionHeading(text: "진행 상태")
                        NaraRow(
                            title: "실행 중인 대화",
                            trailingText: "\(runningSessionCount)",
                            state: .normal
                        ) {
                            Image(systemName: "bolt")
                                .foregroundStyle(palette.fg2)
                                .accessibilityHidden(true)
                        }
                        NaraRow(
                            title: "기다리는 승인",
                            trailingText: "\(pendingApprovals)",
                            state: .normal
                        ) {
                            Image(systemName: "checkmark.shield")
                                .foregroundStyle(palette.fg2)
                                .accessibilityHidden(true)
                        }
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
        }
        .task(id: refreshTaskId) {
            guard let activeSession else {
                model.reset(sessionId: nil, hostId: stores.connection.state.activeProfile?.id)
                return
            }
            await model.refresh(
                sessionId: activeSession.sessionId,
                projectId: activeSession.projectId.isEmpty ? nil : activeSession.projectId,
                hostId: stores.connection.state.activeProfile?.id,
                authContextKey: authContextKey,
                scope: stores.connection.state.activeProfile?.scope,
                workspace: stores.connection.state.workspace,
                liveSurfaceCapabilities: reportedLiveSurfaceCapabilities
            )
        }
        .sheet(
            item: $activeSheet,
            onDismiss: {
                for dest in [
                    OverviewSheetDestination.flowDetail,
                    .artifacts,
                    .workItems,
                    .diff,
                    .github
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
    let onOpenProjectDiff: (String) -> Void
    let onClose: () -> Void

    @State private var expandedFileIds: Set<String> = []

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let totals = OverviewSummary.diffTotals(files)
        NaraSheet(title: "Diff", onClose: onClose) {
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
                if let projectId, !projectId.isEmpty {
                    Button("프로젝트 Diff 열기") {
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
    let onOpenProjectDiff: (String) -> Void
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
                if let projectId, !projectId.isEmpty {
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
