import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

package enum FirstProjectEmptyGuideCopy {
    package static let title = "첫 프로젝트를 추가하세요"
    package static let addProjectLabel = "프로젝트 추가"
    package static let startWithoutProjectLabel = "프로젝트 없이 시작"

    package static func subtitle(
        requiresRepair: Bool,
        isOffline: Bool,
        isReadonly: Bool
    ) -> String {
        if requiresRepair {
            return "연결을 다시 확인하면 첫 프로젝트를 추가할 수 있어요."
        }
        if isOffline {
            return "컴퓨터가 연결되면 첫 프로젝트를 추가할 수 있어요."
        }
        if isReadonly {
            return "보기만 권한에서는 프로젝트를 추가할 수 없어요."
        }
        return "프로젝트마다 대화와 작업이 따로 모여요."
    }

    package static func isOffline(
        connectionState: ConnectionState,
        isHostReachableOnline: Bool = true
    ) -> Bool {
        !isHostReachableOnline || connectionState.isHealthOffline
    }

    package static func canShowActions(
        canEditWorkspace: Bool,
        isLoading: Bool,
        isOffline: Bool = false,
        hasProjectsStore: Bool = true
    ) -> Bool {
        hasProjectsStore && canEditWorkspace && !isLoading && !isOffline
    }
}

struct FirstProjectEmptyGuide: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isHostReachableOnline) private var isHostReachableOnline
    let connectionState: ConnectionState
    let isLoading: Bool
    var hasProjectsStore: Bool = true
    let onAddProject: () -> Void
    let onStartWithoutProject: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isOffline = FirstProjectEmptyGuideCopy.isOffline(
            connectionState: connectionState,
            isHostReachableOnline: isHostReachableOnline
        )
        let isReadonly = connectionState.activeProfile?.scope != .standard
        let subtitle = FirstProjectEmptyGuideCopy.subtitle(
            requiresRepair: connectionState.requiresRepair,
            isOffline: isOffline,
            isReadonly: isReadonly
        )
        let showActions = FirstProjectEmptyGuideCopy.canShowActions(
            canEditWorkspace: connectionState.canEditWorkspace,
            isLoading: isLoading,
            isOffline: isOffline,
            hasProjectsStore: hasProjectsStore
        )
        VStack(spacing: AgentFlowSpace.u3) {
            Text(FirstProjectEmptyGuideCopy.title)
                .font(AgentFlowFont.title.weight(.semibold))
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            Text(subtitle)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg3)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("projects-empty-message")
            if showActions {
                VStack(spacing: AgentFlowSpace.u2) {
                    Button(FirstProjectEmptyGuideCopy.addProjectLabel, action: onAddProject)
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .accessibilityIdentifier("first-project-add-btn")
                    if let onStartWithoutProject {
                        Button(FirstProjectEmptyGuideCopy.startWithoutProjectLabel, action: onStartWithoutProject)
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("first-project-new-chat-btn")
                    }
                }
                .padding(.top, AgentFlowSpace.u1)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u6)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("first-project-empty-guide")
    }
}

public struct EvidenceListView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.projectWorkspaceContext) private var envWorkspaceContext
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @Environment(\.providerDirectory) private var providers
    @Environment(\.naraLayoutTier) private var layoutTier
    @Environment(\.isHostReachableOnline) private var isHostReachableOnline
    private let board: BoardStore
    private let projects: ProjectsStore?
    private let connection: ConnectionStore
    private let qaPendingCount: Int
    private let estopActive: Bool
    private let unreadCount: Int
    private let hasShellConnectionBanner: Bool
    private let workspaceContextOverride: ProjectWorkspaceContext?
    private let onOpen: (BoardCard) -> Void
    private let onOpenSession: ((ProjectSessionSummary, ProjectSummary) -> Void)?
    private let onAttachMaterialToHome: ((ProjectSummary, AttachedMaterialDraft) -> Void)?
    private let onNewSession: ((ProjectSummary) -> Void)?
    private let onOpenQa: (() -> Void)?
    private let onOpenDrawer: (() -> Void)?
    private let onStartWithoutProject: (() -> Void)?
    private let onPair: () -> Void
    @Binding private var selectedProjectId: String?
    private let work: Bool
    private let projectListWidth: CGFloat?
    @State private var page = ProjectPage.overview
    @State private var choosing = false
    @State private var chooserStartsAdding = false
    @State private var searching = false
    @State private var searchQuery = ""
    @State private var needsYouExpanded = false
    @State private var runningExpanded = false
    @State private var pinnedExpanded = true
    @State private var seenPinnedIds: Set<String> = []
    @State private var pinErrorMessage: String?
    @State private var archiveNotice: SessionArchiveNotice?
    @State private var attachStops = AttachStopState()
    @FocusState private var searchFocused: Bool

    public init(
        board: BoardStore,
        selectedProjectId: Binding<String?>,
        work: Bool = false,
        layout: AgentFlowTabLayout = .phone,
        projects: ProjectsStore? = nil,
        connection: ConnectionStore,
        qaPendingCount: Int = 0,
        estopActive: Bool = false,
        unreadCount: Int = 0,
        hasShellConnectionBanner: Bool = false,
        workspaceContextOverride: ProjectWorkspaceContext? = nil,
        initialSearchQuery: String = "",
        onOpen: @escaping (BoardCard) -> Void,
        onOpenSession: ((ProjectSessionSummary, ProjectSummary) -> Void)? = nil,
        onAttachMaterialToHome: ((ProjectSummary, AttachedMaterialDraft) -> Void)? = nil,
        onNewSession: ((ProjectSummary) -> Void)? = nil,
        onOpenQa: (() -> Void)? = nil,
        onOpenDrawer: (() -> Void)? = nil,
        onStartWithoutProject: (() -> Void)? = nil,
        onPair: @escaping () -> Void
    ) {
        self.board = board
        _selectedProjectId = selectedProjectId
        self.work = work
        projectListWidth = work ? nil : layout.projectListWidth
        _page = State(initialValue: work ? .tasks : .overview)
        _searchQuery = State(initialValue: initialSearchQuery)
        self.projects = projects
        self.connection = connection
        self.qaPendingCount = qaPendingCount
        self.estopActive = estopActive
        self.unreadCount = unreadCount
        self.hasShellConnectionBanner = hasShellConnectionBanner
        self.workspaceContextOverride = workspaceContextOverride
        self.onOpen = onOpen
        self.onOpenSession = onOpenSession
        self.onAttachMaterialToHome = onAttachMaterialToHome
        self.onNewSession = onNewSession
        self.onOpenQa = onOpenQa
        self.onOpenDrawer = onOpenDrawer
        self.onStartWithoutProject = onStartWithoutProject
        self.onPair = onPair
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let projectItems = projects?.state.projects ?? []
        let allRuns = board.state.cards.filter {
            if case .afRun = $0.origin { return true } else { return false }
        }
        let activeSelection = selectedProjectId.flatMap { selected in
            (projectItems.contains(where: { $0.id == selected }) || allRuns.contains(where: { $0.projectId == selected }))
                ? selected
                : nil
        }
        let effectiveProjectListWidth: CGFloat? = layoutTier == .phone ? projectListWidth : nil
        HStack(spacing: 0) {
            if activeSelection == nil || effectiveProjectListWidth != nil {
                pane(selection: nil, projects: projectItems, runs: allRuns, palette: palette)
                    .frame(width: effectiveProjectListWidth)
            }
            if effectiveProjectListWidth != nil {
                Divider().overlay(palette.line)
            }
            if let activeSelection {
                pane(selection: activeSelection, projects: projectItems, runs: allRuns, palette: palette)
                    .id(activeSelection)
            } else if effectiveProjectListWidth != nil {
                if !work
                    && connection.state.activeProfile != nil
                    && projects?.state.errorMessage == nil
                    && projectItems.isEmpty
                    && allRuns.isEmpty {
                    FirstProjectEmptyGuide(
                        connectionState: connection.state,
                        isLoading: projects?.state.isLoading == true,
                        hasProjectsStore: projects != nil,
                        onAddProject: openAddProjectSheet,
                        onStartWithoutProject: onStartWithoutProject
                    )
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    Color.clear
                }
            }
        }
        .screenBackground(palette)
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .sheet(
            isPresented: $choosing,
            onDismiss: {
                chooserStartsAdding = false
                NaraSheetSlotHelper.release(id: "evidence-project-chooser", coordinator: sheetCoordinator)
            }
        ) {
            if let projects {
                ProjectChooser(
                    store: projects,
                    connection: connection,
                    selected: activeSelection,
                    home: false,
                    allowsAll: !work,
                    initialAdding: chooserStartsAdding
                ) { project in
                    select(project)
                }
                .environment(\.isHostReachableOnline, isHostReachableOnline)
            }
        }
        #if os(iOS)
        .fullScreenCover(
            isPresented: $searching,
            onDismiss: { NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator) }
        ) {
            if let projects, let onOpenSession {
                TranscriptSearch(
                    store: projects,
                    connection: connection,
                    initialQuery: searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
                ) { session, project in
                    searching = false
                    NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator)
                    onOpenSession(session, project)
                }
            }
        }
        #else
        .sheet(
            isPresented: $searching,
            onDismiss: { NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator) }
        ) {
            if let projects, let onOpenSession {
                TranscriptSearch(
                    store: projects,
                    connection: connection,
                    initialQuery: searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
                ) { session, project in
                    searching = false
                    NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator)
                    onOpenSession(session, project)
                }
            }
        }
        #endif
        .onChange(of: HostDraftScope(connection.state)) { _, _ in
            choosing = false
            searching = false
            NaraSheetSlotHelper.release(id: "evidence-project-chooser", coordinator: sheetCoordinator)
            NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator)
            searchQuery = ""
            archiveNotice = nil
        }
        .onDisappear {
            NaraSheetSlotHelper.release(id: "evidence-project-chooser", coordinator: sheetCoordinator)
            NaraSheetSlotHelper.release(id: "evidence-transcript-search", coordinator: sheetCoordinator)
        }
        .onChange(of: selectedProjectId) { _, _ in
            archiveNotice = nil
        }
    }

    private func openAddProjectSheet() {
        searchFocused = false
        guard projects != nil, connection.state.canEditWorkspace, isHostReachableOnline else { return }
        if NaraSheetSlotHelper.acquire(id: "evidence-project-chooser", coordinator: sheetCoordinator) {
            chooserStartsAdding = true
            choosing = true
        }
    }

    private func openTranscriptSearch() {
        guard onOpenSession != nil, projects != nil else { return }
        searchFocused = false
        if NaraSheetSlotHelper.acquire(id: "evidence-transcript-search", coordinator: sheetCoordinator) {
            searching = true
        }
    }

    private func pane(
        selection activeSelection: String?,
        projects projectItems: [ProjectSummary],
        runs allRuns: [BoardCard],
        palette: AgentFlowPalette
    ) -> some View {
        let selectedProject = activeSelection.flatMap { selected in
            projectItems.first { $0.id == selected }
        }
        let registeredIds = Set(projectItems.map(\.id))
        let orphanRuns = (activeSelection.map { selected in
            allRuns.filter { $0.projectId == selected && !registeredIds.contains($0.projectId ?? "") }
        } ?? allRuns.filter { !registeredIds.contains($0.projectId ?? "") })
        let visibleRuns = activeSelection.map { selected in
            allRuns.filter { $0.projectId == selected }
        } ?? allRuns
        let issues = projects?.state.issues.filter { $0.projectId == activeSelection } ?? []
        let trimmedQuery = searchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let matches = WorkspaceMatches(projectItems, query: activeSelection == nil ? trimmedQuery : "")

        let activeContext = workspaceContextOverride ?? envWorkspaceContext
        let rootProjection = ProjectSessionProjection.build(
            projects: projectItems,
            projectlessSessions: projects?.state.projectlessSessions ?? [],
            notifications: activeContext.notifications,
            approvals: activeContext.approvals,
            query: activeSelection == nil ? trimmedQuery : "",
            filter: .all,
            readNotificationIds: activeContext.readNotificationIds,
            lastReadAt: activeContext.lastReadAt
        )
        let effectiveProjectListWidth: CGFloat? = layoutTier == .phone ? projectListWidth : nil
        return VStack(spacing: 0) {
            if effectiveProjectListWidth == nil || activeSelection == nil {
                if activeSelection == nil, !work, let onOpenDrawer, layoutTier == .phone {
                    HStack(spacing: AgentFlowSpace.u1) {
                        WorkspaceMenuButton(hasAttentionDot: unreadCount > 0 || qaPendingCount > 0, estopActive: estopActive) {
                            searchFocused = false
                            onOpenDrawer()
                        }
                        HStack(spacing: AgentFlowSpace.u2) {
                            Image(systemName: "magnifyingglass")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                                .foregroundStyle(palette.fg3)
                                .accessibilityHidden(true)
                            TextField("프로젝트 검색", text: $searchQuery)
                                .font(AgentFlowFont.ui)
                                .textFieldStyle(.plain)
                                .autocorrectionDisabled()
                                .submitLabel(.search)
                                .onSubmit { openTranscriptSearch() }
                                .accessibilityIdentifier("workspace-search")
                                .foregroundStyle(palette.fg)
                                .focused($searchFocused)
                                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                            if !searchQuery.isEmpty {
                                Button {
                                    searchQuery = ""
                                } label: {
                                    Image(systemName: "xmark.circle.fill")
                                        .font(.system(size: AgentFlowComponentSize.iconSm))
                                        .foregroundStyle(palette.fg4)
                                        .frame(width: 32, height: 32)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("검색어 지우기")
                            }
                        }
                        .padding(.leading, AgentFlowSpace.u3)
                        .padding(.trailing, searchQuery.isEmpty ? AgentFlowSpace.u3 : AgentFlowSpace.u1)
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
                        .background(Capsule(style: .continuous).fill(palette.s1))
                        .contentShape(Capsule(style: .continuous))
                        .onTapGesture { searchFocused = true }

                        let canAddProject = projects != nil
                            && connection.state.activeProfile != nil
                            && connection.state.canEditWorkspace
                            && isHostReachableOnline
                            && projects?.state.isLoading != true
                        Button(action: openAddProjectSheet) {
                            Image(systemName: "plus")
                                .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                                .foregroundStyle(canAddProject ? palette.fg : palette.fg4)
                                .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!canAddProject)
                        .accessibilityLabel("프로젝트 추가")
                        .accessibilityIdentifier("project-add-button")
                    }
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
                } else {
                    AgentFlowMobileHeader(
                        title: activeSelection == nil ? "프로젝트 목록" : "프로젝트",
                        leading: {
                            if activeSelection != nil || work {
                                AgentFlowCircleIconButton(
                                    systemName: "chevron.left",
                                    accessibilityLabel: work ? "뒤로" : "전체 목록",
                                    accessibilityIdentifier: "project-detail-back"
                                ) {
                                    select(nil)
                                }
                            } else if projects != nil {
                                AgentFlowCircleIconButton(
                                    systemName: "folder",
                                    accessibilityLabel: "프로젝트 선택 · \(projectItems.count)개"
                                ) {
                                    choosing = true
                                }
                            } else {
                                Color.clear.frame(width: 44, height: 44)
                            }
                        },
                        trailing: {
                            if activeSelection != nil, projects != nil {
                                AgentFlowCircleIconButton(systemName: "chevron.down", accessibilityLabel: "프로젝트 전환") {
                                    choosing = true
                                }
                            } else {
                                Color.clear.frame(width: 44, height: 44)
                            }
                        }
                    )
                }
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if connection.state.activeProfile == nil {
                        EmptyStateCard(
                            title: "연결된 Nara가 없습니다",
                            detail: "기기를 연결하면 등록된 프로젝트와 작업 · PR 변경 내용을 볼 수 있습니다.",
                            actionTitle: "기기 연결",
                            action: onPair
                        )
                    } else {
                        if let projError = projects?.state.errorMessage, !hasShellConnectionBanner, activeSelection == nil || effectiveProjectListWidth == nil {
                            RefusalNoticeBanner(title: "프로젝트를 불러오지 못했습니다", detail: projError)
                        }

                        if activeSelection == nil, projects != nil, !(layoutTier == .phone && !work && onOpenDrawer != nil) {
                            HStack(spacing: AgentFlowSpace.u3) {
                                Image(systemName: "magnifyingglass")
                                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                    .foregroundStyle(palette.fg3)
                                    .accessibilityHidden(true)
                                TextField(onOpenSession == nil ? "프로젝트 이름" : "프로젝트 검색", text: $searchQuery)
                                    .font(AgentFlowFont.body)
                                    .textFieldStyle(.plain)
                                    .autocorrectionDisabled()
                                    .submitLabel(.search)
                                    .onSubmit {
                                        openTranscriptSearch()
                                    }
                                    .accessibilityIdentifier("workspace-search")
                                    .foregroundStyle(palette.fg)
                                    .focused($searchFocused)
                                    .frame(minHeight: 44)
                                if !searchQuery.isEmpty {
                                    Button {
                                        searchQuery = ""
                                    } label: {
                                        Image(systemName: "xmark.circle.fill")
                                            .foregroundStyle(palette.fg4)
                                            .frame(minWidth: 44, minHeight: 44)
                                            .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .frame(minWidth: 44, minHeight: 44)
                                    .contentShape(Rectangle())
                                    .accessibilityLabel("검색어 지우기")
                                }
                            }
                            .padding(.leading, AgentFlowSpace.u4)
                            .padding(.trailing, searchQuery.isEmpty ? AgentFlowSpace.u4 : AgentFlowSpace.u1)
                            .frame(minHeight: AgentFlowComponentSize.composerButton)
                            .background(Capsule(style: .continuous).fill(palette.s1))
                            .contentShape(Capsule(style: .continuous))
                            .onTapGesture { searchFocused = true }
                        }

                        if projects?.state.errorMessage == nil
                            && (activeSelection == nil ? projectItems.isEmpty && trimmedQuery.isEmpty : selectedProject == nil)
                            && visibleRuns.isEmpty {
                            if activeSelection == nil && !work {
                                if effectiveProjectListWidth == nil {
                                    FirstProjectEmptyGuide(
                                        connectionState: connection.state,
                                        isLoading: projects?.state.isLoading == true,
                                        hasProjectsStore: projects != nil,
                                        onAddProject: openAddProjectSheet,
                                        onStartWithoutProject: onStartWithoutProject
                                    )
                                }
                            } else {
                                Text("+로 프로젝트를 추가하세요.")
                                    .font(AgentFlowFont.ui)
                                    .foregroundStyle(palette.fg3)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(.vertical, AgentFlowSpace.u2)
                                    .accessibilityIdentifier("projects-empty-message")
                            }
                        }

                        if activeSelection == nil, projects != nil {
                            let projectedIds = Set(rootProjection.items.map(\.session.id))
                            let allPinnedProjectEntries = work ? [] : ConversationPinOrdering.collectPinned(
                                projects: projectItems,
                                projectlessSessions: [],
                                includeProjectless: false
                            )
                            let allPinnedProjectIds = Set(allPinnedProjectEntries.map(\.id))
                            let pinnedProjectEntries = allPinnedProjectEntries.filter { projectedIds.contains($0.id) }
                            let pinnedProjectIds = Set(pinnedProjectEntries.map(\.id))
                            if let pinErrorMessage, !work {
                                NaraNote(
                                    message: "고정 상태를 바꾸지 못했어요",
                                    reason: pinErrorMessage,
                                    tone: .failed,
                                    actionTitle: "닫기",
                                    onAction: { self.pinErrorMessage = nil }
                                )
                                .accessibilityIdentifier("projects-pin-error")
                            }
                            if !work && !pinnedProjectEntries.isEmpty {
                                NaraPinnedConversationsSection(
                                    entries: pinnedProjectEntries,
                                    allPinnedIds: allPinnedProjectIds,
                                    isFiltering: !trimmedQuery.isEmpty,
                                    isExpanded: $pinnedExpanded,
                                    seenIds: $seenPinnedIds,
                                    onOpen: { session, project in
                                        searchFocused = false
                                        if let project {
                                            onOpenSession?(session, project)
                                        }
                                    },
                                    onTogglePin: connection.state.canEditWorkspace ? { session in
                                        pinErrorMessage = nil
                                        ConversationPinActions.toggle(
                                            session: session,
                                            projects: projects,
                                            connection: connection,
                                            onError: { pinErrorMessage = $0 }
                                        )
                                    } : nil
                                )
                            }
                            if !work && trimmedQuery.isEmpty && (!rootProjection.needsYou.isEmpty || !rootProjection.running.isEmpty) {
                                NaraPrioritySessionGroupsView(
                                    projection: rootProjection,
                                    needsYouExpanded: $needsYouExpanded,
                                    runningExpanded: $runningExpanded,
                                    excludingSessionIds: pinnedProjectIds,
                                    onOpen: { session, project in
                                        searchFocused = false
                                        onOpenSession?(session, project)
                                    },
                                    onResetFilter: nil
                                )
                            }
                            if !trimmedQuery.isEmpty {
                                if onOpenSession != nil {
                                    Button {
                                        openTranscriptSearch()
                                    } label: {
                                        HStack(spacing: AgentFlowSpace.u3) {
                                            Image(systemName: "magnifyingglass")
                                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                                .foregroundStyle(palette.accent)
                                                .accessibilityHidden(true)
                                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                                Text("전체 대화에서 찾기")
                                                    .font(AgentFlowFont.ui.weight(.semibold))
                                                    .foregroundStyle(palette.fg)
                                                Text("\"\(trimmedQuery)\" 내용까지 검색")
                                                    .font(AgentFlowFont.xxs)
                                                    .foregroundStyle(palette.fg3)
                                                    .lineLimit(1)
                                                    .truncationMode(.tail)
                                            }
                                            Spacer(minLength: 0)
                                            Image(systemName: "chevron.right")
                                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                                .foregroundStyle(palette.fg4)
                                                .accessibilityHidden(true)
                                        }
                                        .padding(.horizontal, AgentFlowSpace.u2)
                                        .padding(.vertical, AgentFlowSpace.u2)
                                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                                        .contentShape(Rectangle())
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("workspace-search-all-transcripts")
                                }
                                let mergedConversations = Self.deduplicatedSearchConversations(
                                    rootItems: rootProjection.items,
                                    textMatches: matches.conversations,
                                    excludingSessionIds: pinnedProjectIds,
                                    useFilterOnly: false
                                )
                                if matches.projects.isEmpty && pinnedProjectEntries.isEmpty && (onOpenSession == nil || mergedConversations.isEmpty) {
                                    NaraNote(
                                        message: "검색 결과가 없어요",
                                        reason: onOpenSession == nil ? "다른 프로젝트 이름으로 검색해 보세요." : "다른 프로젝트 이름이나 대화 제목으로 검색해 보세요.",
                                        tone: .neutral,
                                        actionTitle: "검색어 지우기",
                                        onAction: { searchQuery = ""; searchFocused = true }
                                    )
                                } else {
                                    projectRows("프로젝트 \(matches.projects.count)개", matches.projects, palette: palette)
                                    if let onOpenSession, !mergedConversations.isEmpty {
                                        WorkspaceConversationResults(matches: mergedConversations) { match in
                                            searchFocused = false
                                            onOpenSession(match.session, match.project)
                                        }
                                        .id(trimmedQuery)
                                    }
                                }
                            } else {
                                let directory = ProjectDirectory(projectItems)
                                projectRows("고정한 프로젝트", directory.pinned, palette: palette)
                                projectRows("최근", directory.recent, palette: palette)
                                projectRows("프로젝트 \(directory.other.count)개", directory.other, palette: palette)
                            }
                        }
                        if let project = selectedProject {
                            let effectivePage: ProjectPage = ProjectPage.sanitizedPage(page, for: project).page
                            let projectRuns = effectivePage == .tasks ? visibleRuns.filter { $0.projectId == project.id } : []
                            let stopRequest = AttachStopRequest(scope: DirectoryScope(connection.state), projectID: project.id, active: effectivePage == .tasks, reloading: board.state.isLoading)
                            let stops = effectivePage == .tasks ? attachStops.visible(projectID: project.id, scope: stopRequest.scope) : []
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                                if !project.isGeneralProject {
                                    Label(project.githubRepository?.split(separator: "/").first.map(String.init) ?? "미확인", systemImage: "book.closed")
                                        .font(AgentFlowFont.ui)
                                        .foregroundStyle(palette.fg3)
                                }
                                Text(project.name)
                                    .font(AgentFlowFont.h2)
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .accessibilityAddTraits(.isHeader)
                                if let projects {
                                    ProjectWorkspace(
                                        project: project,
                                        store: projects,
                                        connection: connection,
                                        open: onOpenSession,
                                        onAttachMaterialToHome: onAttachMaterialToHome,
                                        onNewSession: onNewSession,
                                        onArchiveNotice: { archiveNotice = $0 },
                                        page: $page,
                                        contextOverride: workspaceContextOverride
                                    )
                                    .id(project.id)
                                }
                                if effectivePage == .tasks && projectRuns.isEmpty && issues.isEmpty && attachStops.hasNone(projectID: project.id, scope: stopRequest.scope) {
                                    Text("표시할 작업이나 PR이 없습니다.").foregroundStyle(.secondary)
                                }
                                if let archiveNotice, effectivePage == .overview {
                                    NaraNote(
                                        message: archiveNotice.titleKo,
                                        reason: archiveNotice.message,
                                        tone: archiveNotice.isFailure ? .failed : .neutral,
                                        actionTitle: "닫기",
                                        onAction: { self.archiveNotice = nil }
                                    )
                                    .accessibilityIdentifier("evidence-archive-worktree-notice")
                                }
                                ForEach(projectRuns) { card in
                                    runRowButton(card, palette: palette)
                                }
                                AttachStopSection(
                                    stops: stops,
                                    failed: effectivePage == .tasks && attachStops.hasFailed(projectID: project.id, scope: stopRequest.scope)
                                )
                            }
                            .modifier(AttachStopLoader(request: stopRequest, connection: connection, state: $attachStops))
                            .id("workspace-detail-\(project.id)")
                        }

                        if !orphanRuns.isEmpty {
                            SectionHeading(text: UserFacingCopy.projectWorkPrSectionTitle)
                            ForEach(orphanRuns) { card in
                                runRowButton(card, palette: palette)
                            }
                        }

                        let selectedEffectivePage = selectedProject.map { ProjectPage.sanitizedPage(page, for: $0).page }
                        if activeSelection != nil && selectedEffectivePage == .tasks && !issues.isEmpty {
                            SectionHeading(text: "열린 이슈")
                            ForEach(issues) { issue in
                                HStack(spacing: AgentFlowSpace.u3) {
                                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                        Text("#\(issue.number) \(issue.title)")
                                            .font(AgentFlowFont.ui.weight(.semibold))
                                            .foregroundStyle(palette.fg)
                                            .multilineTextAlignment(.leading)
                                        if let assignee = issue.assignee, !assignee.isEmpty {
                                            Text(assignee)
                                                .font(AgentFlowFont.xxs)
                                                .foregroundStyle(palette.fg3)
                                        }
                                    }
                                    Spacer(minLength: 0)
                                    CardStateBadge(state: issue.cardState)
                                }
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .agentFlowCard()
                            }
                        }

                        if let onOpenQa, activeSelection == nil, layoutTier != .phone {
                            SectionHeading(text: "도구")
                            Button(action: onOpenQa) {
                                NavRowLabel(
                                    title: "모바일 QA",
                                    subtitle: qaPendingCount > 0 ? "승인 대기 \(qaPendingCount)건 · 결과 및 증거 확인" : "요청 조회·승인·결과 확인"
                                )
                            }
                            .buttonStyle(TactileCardButtonStyle())
                        }
                    }
                }
                .padding(.horizontal, AgentFlowLayout.screenHorizontalPadding)
                .padding(.top, AgentFlowSpace.u1)
                .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
            }
            .scrollDismissesKeyboard(.interactively)
            .refreshable {
                board.send(.load)
                projects?.send(.load)
            }
            if activeSelection == nil,
               connection.state.activeProfile != nil,
               projects != nil,
               onOpenSession != nil {
                Button("전체 검색") {
                    openTranscriptSearch()
                }
                .keyboardShortcut("k")
                .frame(width: .zero, height: .zero)
                .clipped()
                .opacity(0)
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
        }
    }

    nonisolated static func deduplicatedSearchConversations(
        rootItems: [PrioritizedProjectSession],
        textMatches: [WorkspaceMatches.Conversation],
        excludingSessionIds: Set<String>,
        useFilterOnly: Bool
    ) -> [WorkspaceMatches.Conversation] {
        if useFilterOnly {
            return rootItems
                .filter { !excludingSessionIds.contains($0.session.id) }
                .map { WorkspaceMatches.Conversation(project: $0.project, session: $0.session) }
        }
        var seen = excludingSessionIds
        var result: [WorkspaceMatches.Conversation] = []
        for conv in textMatches where seen.insert(conv.session.id).inserted {
            result.append(conv)
        }
        for entry in rootItems where seen.insert(entry.session.id).inserted {
            result.append(WorkspaceMatches.Conversation(project: entry.project, session: entry.session))
        }
        return result
    }

    private func select(_ project: ProjectSummary?) {
        searchFocused = false
        selectedProjectId = project?.id
        page = work ? .tasks : .overview
        if let project { projects?.send(.selectProject(project.id)) }
    }

    @ViewBuilder private func projectRows(
        _ title: String,
        _ rows: [ProjectSummary],
        palette: AgentFlowPalette
    ) -> some View {
        if !rows.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                VStack(spacing: 0) {
                    ForEach(rows) { project in
                        let selected = (layoutTier == .phone ? projectListWidth : nil) != nil && project.id == selectedProjectId
                        Button { select(project) } label: {
                            HStack(spacing: AgentFlowSpace.u3) {
                                Image(systemName: project.pinned == true ? "pin" : "folder")
                                    .font(.system(size: AgentFlowComponentSize.iconLg, weight: .regular))
                                    .foregroundStyle(palette.fg3)
                                    .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    Text(project.name)
                                        .font(AgentFlowFont.ui.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .multilineTextAlignment(.leading)
                                        .lineLimit(2)
                                        .truncationMode(.tail)
                                    Text(
                                        project.needsYouCount > 0
                                            ? "대화 \(project.sessions.count)개 · 확인 필요 \(project.needsYouCount)개"
                                            : "대화 \(project.sessions.count)개"
                                    )
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                                    .lineLimit(1)
                                }
                                Spacer(minLength: AgentFlowSpace.u2)
                                if selected {
                                    Text("선택됨").font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.tileFg)
                                        .padding(AgentFlowSpace.u1_5)
                                        .background(palette.tileBg, in: RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
                                } else if project.needsYouCount > 0 {
                                    Text("\(project.needsYouCount)")
                                        .font(AgentFlowFont.xxs.weight(.medium))
                                        .monospacedDigit()
                                        .foregroundStyle(palette.radioSelected)
                                }
                            }
                            .padding(.horizontal, AgentFlowSpace.u2)
                            .padding(.vertical, AgentFlowSpace.u2)
                            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityAddTraits(selected ? .isSelected : [])
                        .accessibilityIdentifier("workspace-project-\(project.id)")
                    }
                }
            }
        }
    }

    private func runRowButton(_ card: BoardCard, palette: AgentFlowPalette) -> some View {
        Button {
            onOpen(card)
        } label: {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                Text(card.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .multilineTextAlignment(.leading)
                let meta = card.metaLine(now: Date())
                if !meta.isEmpty {
                    Text(meta)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                AgentFlowWrapLayout(spacing: AgentFlowLegacySpace.v7) {
                    CardStateBadge(state: card.cardState, rawLabel: card.rawState)
                    if let label = card.localizedKindLabelKo {
                        KindTag(label)
                    }
                }
            }
            .padding(AgentFlowLegacySpace.v13)
            .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
            .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}

private struct WorkspaceConversationResults: View {
    let matches: [WorkspaceMatches.Conversation]
    let open: (WorkspaceMatches.Conversation) -> Void
    private static let batchSize = 40
    @State private var limit = batchSize

    var body: some View {
        SectionHeading(text: "대화 \(matches.count)개")
        AgentFlowGroupedBox {
            ForEach(matches.prefix(limit)) { match in
                if match.id != matches.first?.id { AgentFlowGroupedRowDivider() }
                Button { open(match) } label: {
                    NavRowLabel(title: ProjectSessionProjection.displayTitle(for: match.session), subtitle: match.project.name)
                        .multilineTextAlignment(.leading)
                }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityIdentifier("project-search-session-\(match.session.id)")
            }
        }
        if matches.count > limit {
            Button("\(min(Self.batchSize, matches.count - limit))개 더 보기") { limit += Self.batchSize }
                .frame(minHeight: AgentFlowComponentSize.composerButton)
        }
    }
}

public struct EvidenceDetailView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let evidence: EvidenceStore
    private let card: BoardCard
    private let authenticate: () async -> Bool
    private let loadImage: (VisualEvidenceItem) async throws -> Data
    @State private var unlocked = false
    private let runActionsBlocked: String?
    @State private var lockMessage: String?
    @State private var actionDiagnosticsExpanded = false
    @State private var zoomedImage: ZoomedVisual?
    @State private var conflictSnapshot: WorktreeConflictSnapshot?

    private struct ZoomedVisual: Identifiable {
        let id: String
        let title: String
        let image: Image
        let caption: String
    }

    public init(
        evidence: EvidenceStore,
        card: BoardCard,
        authenticate: @escaping () async -> Bool,
        loadImage: @escaping (VisualEvidenceItem) async throws -> Data,
        runActionsBlocked: String? = nil
    ) {
        self.runActionsBlocked = runActionsBlocked
        self.evidence = evidence
        self.card = card
        self.authenticate = authenticate
        self.loadImage = loadImage
    }

    private func unlock() async {
        guard !unlocked else { return }
        if await authenticate() {
            unlocked = true
            lockMessage = nil
            evidence.send(.open(card))
        } else {
            lockMessage = "Face ID 확인이 끝나지 않았습니다. 다시 시도해 주세요."
        }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = evidence.state
        ScrollView {
            LazyVStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if state.isLoading && state.evidence == nil {
                    ProgressView().frame(maxWidth: .infinity)
                }
                if let error = state.errorMessage {
                    NaraNote(message: "변경 내용을 불러오지 못했습니다", reason: error, tone: .failed)
                }
                if !unlocked {
                    NaraNote(
                        message: "Face ID로 열 수 있습니다",
                        reason: lockMessage ?? "Diff와 검증 결과는 Face ID로 확인한 뒤에만 보여 줍니다.",
                        tone: .neutral,
                        actionTitle: "Face ID로 열기",
                        actionIdentifier: "evidence-faceid-unlock",
                        onAction: { Task { await unlock() } }
                    )
                }
                if unlocked, let item = state.evidence {
                    header(item, palette: palette)
                    WorktreeConflictNote(conflicts: conflictSnapshot?.conflicts ?? [])
                    diffSection(item, state: state, palette: palette)
                    visualSection(item, palette: palette)
                    factsSection(item, palette: palette)
                    actionsSection(item, state: state, palette: palette)
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle(card.title)
        .task { await unlock() }
        .worktreeConflicts(
            projectId: state.evidence?.projectId,
            sessionId: state.evidence?.sessionId,
            isEnabled: unlocked,
            into: $conflictSnapshot
        )
        .overlay {
            if let zoomedImage {
                NaraFullScreenImageOverlay(
                    title: zoomedImage.title,
                    image: zoomedImage.image,
                    caption: zoomedImage.caption,
                    onDismiss: { self.zoomedImage = nil }
                )
            }
        }
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }

    private func header(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        HStack {
            CardStateBadge(state: item.cardState)
            if item.diffUnavailableReason == nil {
                Text("+\(item.totalAdditions) −\(item.totalDeletions)")
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
            Spacer(minLength: 0)
        }
    }

    @ViewBuilder
    private func diffSection(_ item: RunEvidence, state: EvidenceState, palette: AgentFlowPalette) -> some View {
        NaraView(
            title: "변경 내용",
            emptyMessage: item.diffFiles.isEmpty && item.diffUnavailableReason == nil && item.riskBriefing == nil
                ? "변경된 파일이 아직 없습니다." : nil
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let briefing = item.riskBriefing {
                    NaraNote(message: briefing.title, reason: briefing.lines.joined(separator: "\n"), tone: .neutral)
                        .accessibilityIdentifier("evidence-risk-briefing")
                }
                if let reason = item.diffUnavailableReason {
                    NaraNote(message: "변경 내용을 불러오지 못했어요", reason: reason, tone: .failed)
                        .accessibilityIdentifier("evidence-diff-unavailable")
                }
                if !item.diffFiles.isEmpty {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(DiffLayout.allCases, id: \.self) { layout in
                            FilterChip(title: layout.rawValue, isSelected: state.layout == layout) {
                                evidence.send(.setLayout(layout))
                            }
                            .accessibilityIdentifier("evidence-diff-layout-\(layout.rawValue.lowercased())")
                        }
                        KindTag("\(item.diffFiles.count) files")
                        Spacer(minLength: 0)
                    }
                }
                ForEach(item.diffFiles) { file in
                    let diffShape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text(file.path).font(AgentFlowFont.monoSmall.weight(.semibold)).foregroundStyle(palette.fg)
                            Spacer(minLength: 0)
                            diffStatChip("+\(file.additions)", color: palette.diffAdd)
                            diffStatChip("−\(file.deletions)", color: palette.diffDel)
                        }
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .padding(.vertical, AgentFlowSpace.u2)
                        .background(palette.s1)
                        Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                        ScrollView(.horizontal, showsIndicators: false) {
                            if state.layout == .unified {
                                unified(file.lines, palette: palette)
                            } else {
                                split(file.lines, palette: palette)
                            }
                        }
                    }
                    .background(diffShape.fill(palette.sunk))
                    .clipShape(diffShape)
                    .overlay(diffShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                }
            }
        }
    }

    private func diffStatChip(_ text: String, color: Color) -> some View {
        Text(text)
            .font(AgentFlowFont.monoXxs)
            .foregroundStyle(color)
            .padding(.horizontal, AgentFlowSpace.u1_5)
            .padding(.vertical, AgentFlowSpace.u0_5)
            .background(Capsule(style: .continuous).fill(color.opacity(0.13)))
            .overlay(Capsule(style: .continuous).strokeBorder(color.opacity(0.26), lineWidth: AgentFlowBorder.hairline))
    }

    private func unified(_ lines: [DiffHunkLine], palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(lines) { line in
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(line.newLine.map(String.init) ?? line.oldLine.map(String.init) ?? "")
                        .frame(width: 32, alignment: .trailing)
                        .foregroundStyle(palette.fg4)
                    Text(marker(line.kind) + line.text)
                        .foregroundStyle(lineForeground(line.kind, palette: palette))
                }
                .font(AgentFlowFont.monoSmall)
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u0_5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(background(line.kind, palette: palette))
            }
        }
    }

    private func split(_ lines: [DiffHunkLine], palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: 0) {
            column(lines, side: .old, palette: palette)
            Divider().overlay(palette.line)
            column(lines, side: .new, palette: palette)
        }
    }

    private enum Side { case old, new }

    private func column(_ lines: [DiffHunkLine], side: Side, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(lines) { line in
                let shown = line.kind == .context || (side == .old ? line.kind == .deletion : line.kind == .addition)
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Text(shown ? (side == .old ? line.oldLine : line.newLine).map(String.init) ?? "" : "")
                        .frame(width: 32, alignment: .trailing)
                        .foregroundStyle(palette.fg4)
                    Text(shown ? line.text : " ")
                        .foregroundStyle(shown ? lineForeground(line.kind, palette: palette) : palette.fg)
                }
                .font(AgentFlowFont.monoSmall)
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u0_5)
                .frame(minWidth: 180, alignment: .leading)
                .background(shown ? background(line.kind, palette: palette) : Color.clear)
            }
        }
    }

    private func marker(_ kind: DiffHunkLine.Kind) -> String {
        switch kind {
        case .addition: return "+ "
        case .deletion: return "− "
        case .context: return "  "
        }
    }

    private func lineForeground(_ kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .addition: return palette.diffAdd
        case .deletion: return palette.diffDel
        case .context: return palette.fg
        }
    }

    private func background(_ kind: DiffHunkLine.Kind, palette: AgentFlowPalette) -> Color {
        switch kind {
        case .addition: return palette.diffAdd.opacity(0.14)
        case .deletion: return palette.diffDel.opacity(0.14)
        case .context: return Color.clear
        }
    }

    @ViewBuilder
    private func visualSection(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        SectionHeading(text: "시각 증거")
        if item.visualItems.isEmpty {
            NaraNote(message: "시각 증거가 없습니다", reason: "서버에 기록된 이미지 증거가 없습니다.", tone: .neutral)
        } else {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ForEach(item.visualItems) { visual in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        EvidenceImageView(
                            item: visual,
                            load: loadImage,
                            onTapImage: { image in
                                zoomedImage = ZoomedVisual(
                                    id: visual.id,
                                    title: "시각 증거",
                                    image: image,
                                    caption: "해시 \(visual.shaPrefix) · 무결성 검증됨"
                                )
                            }
                        )
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
        }
    }

    private func factsSection(_ item: RunEvidence, palette: AgentFlowPalette) -> some View {
        var primaryFacts: [AuthorityFact] = [
            AuthorityFact(label: "검증 상태", value: item.verificationStatusLabelKo),
            AuthorityFact(label: "변경 규모", value: "+\(item.totalAdditions) −\(item.totalDeletions)")
        ]
        if let pr = item.pullRequest {
            primaryFacts.append(AuthorityFact(label: "PR 상태", value: pr.merged ? "머지됨" : "PR 열림"))
        }

        var diagnostics: [AuthorityFact] = [
            AuthorityFact(label: "작업 ID", value: item.runId),
            AuthorityFact(label: "완료 검증", value: item.isRunDoneVerified ? "완료 검증됨" : "검증 대기 중")
        ]
        if let pr = item.pullRequest {
            diagnostics.append(AuthorityFact(label: "커밋 SHA", value: String(pr.sha.prefix(12))))
        }
        for visual in item.visualItems {
            diagnostics.append(AuthorityFact(id: "vis-\(visual.id)", label: "증거 해시", value: visual.shaPrefix))
        }

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AuthoritySummaryCard(
                summary: AuthoritySummary(
                    title: item.verificationStatusLabelKo,
                    runId: item.runId,
                    sha256: "",
                    facts: primaryFacts,
                    diagnosticFacts: diagnostics
                )
            )
            if !item.isRunDoneVerified {
                Text("서버 검증이 끝나기 전에는 완료로 표시하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
    }

    @ViewBuilder
    private func actionsSection(_ item: RunEvidence, state: EvidenceState, palette: AgentFlowPalette) -> some View {
        if let result = state.lastResult {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let code = result.afExit {
                    ExitCodeBadge(exitCode: code)
                } else {
                    Text("실행이 종료되었습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                }
                if !result.stderr.isEmpty {
                    DisclosureGroup(isExpanded: $actionDiagnosticsExpanded) {
                        Text(result.stderr)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.top, AgentFlowSpace.u1)
                    } label: {
                        Text(UserFacingCopy.diagnosticsSectionTitle)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .tint(palette.fg3)
                }
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
        }
        RunActionsSection(
            actions: item.actions, state: state, blockedReason: runActionsBlocked, onReread: { evidence.send(.reread) }
        ) { action, answer in
            evidence.send(.perform(action, answer: answer))
        }
    }
}

private struct EvidenceImageView: View {
    @Environment(\.colorScheme) private var colorScheme
    let item: VisualEvidenceItem
    let load: (VisualEvidenceItem) async throws -> Data
    let onTapImage: (Image) -> Void
    @State private var phase: Phase = .loading

    private enum Phase {
        case loading
        case loaded(Image)
        case failed(String)
    }

    var body: some View {
        Group {
            switch phase {
            case .loading:
                ProgressView().frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlLg * 2)
            case .loaded(let image):
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Button {
                        onTapImage(image)
                    } label: {
                        image
                            .resizable()
                            .scaledToFit()
                            .frame(maxWidth: .infinity)
                            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("시각 증거 크게 보기")
                    .accessibilityIdentifier("evidence-image-\(item.id)")
                    NaraOut(
                        name: "증거 · \(item.shaPrefix)",
                        author: "무결성 검증됨 · 탭해서 크게 보기",
                        kindIcon: "photo",
                        status: .verified
                    ) {
                        onTapImage(image)
                    }
                }
            case .failed(let message):
                NaraNote(message: "시각 증거를 열지 못했습니다", reason: message, tone: .failed)
            }
        }
        .task(id: item.id) {
            do {
                let data = try await load(item)
                if let image = Self.image(from: data) {
                    phase = .loaded(image)
                } else {
                    phase = .failed("이미지를 해석하지 못했습니다.")
                }
            } catch {
                phase = .failed(UserFacingCopy.errorMessageKo(error))
            }
        }
    }

    private static func image(from data: Data) -> Image? {
        #if canImport(UIKit)
        return UIImage(data: data).map { Image(uiImage: $0) }
        #elseif canImport(AppKit)
        return NSImage(data: data).map { Image(nsImage: $0) }
        #else
        return nil
        #endif
    }
}
