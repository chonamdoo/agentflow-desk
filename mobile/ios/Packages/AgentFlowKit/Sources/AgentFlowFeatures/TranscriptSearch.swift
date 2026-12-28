import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct TranscriptSearch: View {
    nonisolated private static let projectlessFilterId = "__projectless__"

    private struct Request: Equatable {
        let session: WorkspaceRequest
        let query: String
        let project: String?
        let cursor: String?
        let ownerOnly: Bool
        let includeArchived: Bool
        let generation: Int
    }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.searchHitHost) private var searchHitHost
    @Environment(\.projectWorkspaceContext) private var workspaceContext
    @Environment(\.providerDirectory) private var providerDirectory
    let store: ProjectsStore
    let connection: ConnectionStore
    let initialProjectId: String?
    let initialOwnerOnly: Bool
    let recallClientOverride: (any ConversationRecallClientProtocol)?
    let onQuoteOnce: ((OwnerItemSource) -> Void)?
    let onApprovedMemory: ((RecallMemory) -> Void)?
    let open: (ProjectSessionSummary, ProjectSummary) -> Void
    private let workspaceOverride: WorkspaceClient?

    @State private var text: String
    @State private var opened: SearchHitTarget?
    @State private var projectId: String?
    @State private var provider: String?
    @State private var statusFilter: ProjectConversationFilter = .all
    @State private var ownerOnly: Bool
    @State private var includeArchived = false
    @State private var cursor: String?
    @State private var next: String?
    @State private var generation = 0
    @State private var hits: [TranscriptPage.Hit] = []
    @State private var loading = false
    @State private var failure: String?
    @State private var showingFilters = false
    @State private var ownerViewModel: OwnerRecallSearchViewModel
    @FocusState private var searchFocused: Bool

    init(
        store: ProjectsStore,
        connection: ConnectionStore,
        initialProjectId: String? = nil,
        initialOwnerOnly: Bool = false,
        recallClientOverride: (any ConversationRecallClientProtocol)? = nil,
        onQuoteOnce: ((OwnerItemSource) -> Void)? = nil,
        onApprovedMemory: ((RecallMemory) -> Void)? = nil,
        initialQuery: String = "",
        workspaceOverride: WorkspaceClient? = nil,
        open: @escaping (ProjectSessionSummary, ProjectSummary) -> Void
    ) {
        self.store = store
        self.connection = connection
        let normalizedInitialProjectId: String? = {
            guard let trimmed = initialProjectId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !trimmed.isEmpty else {
                return nil
            }
            return trimmed
        }()
        self.initialProjectId = normalizedInitialProjectId
        self.initialOwnerOnly = initialOwnerOnly
        self.recallClientOverride = recallClientOverride
        self.onQuoteOnce = onQuoteOnce
        self.onApprovedMemory = onApprovedMemory
        self.open = open
        self.workspaceOverride = workspaceOverride
        self._text = State(initialValue: initialQuery)
        self._projectId = State(initialValue: normalizedInitialProjectId)
        self._ownerOnly = State(initialValue: initialOwnerOnly)
        self._ownerViewModel = State(
            initialValue: OwnerRecallSearchViewModel(
                hostId: connection.state.activeProfile?.id,
                canEditWorkspace: connection.state.canEditWorkspace
            )
        )
    }

    nonisolated static func emptyPromptText(projectName: String?) -> String {
        if let name = projectName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
            return "\(name)의 보관하지 않은 대화에서 검색합니다."
        }
        return "모든 프로젝트의 보관하지 않은 대화에서 검색합니다."
    }

    nonisolated static func ownerEmptyPromptText(projectName: String?) -> String {
        if let name = projectName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
            return "\(name)에서 내가 직접 보낸 지시만 찾습니다."
        }
        return "내가 직접 보낸 지시만 찾습니다."
    }

    nonisolated static func canRunQuery(requiresRepair: Bool) -> Bool {
        !requiresRepair
    }

    nonisolated static func matchesProjectId(_ sessionProjectId: String, filter projectId: String?) -> Bool {
        guard let projectId else { return true }
        let trimmed = sessionProjectId.trimmingCharacters(in: .whitespacesAndNewlines)
        if projectId == Self.projectlessFilterId {
            return trimmed.isEmpty
        }
        return trimmed == projectId
    }

    nonisolated static func filterHits(
        _ hits: [TranscriptPage.Hit],
        entryBySessionId: [String: PrioritizedProjectSession],
        includeArchived: Bool,
        projectId: String?,
        provider: String?,
        statusFilter: ProjectConversationFilter
    ) -> [TranscriptPage.Hit] {
        hits.filter { hit in
            guard let entry = entryBySessionId[hit.sessionId] else {
                guard includeArchived,
                      provider == nil,
                      statusFilter == .all,
                      projectId != Self.projectlessFilterId else {
                    return false
                }
                return true
            }
            guard matchesProjectId(entry.session.projectId, filter: projectId) else { return false }
            guard provider == nil || provider == entry.session.provider else { return false }
            switch statusFilter {
            case .all: return true
            case .running: return entry.isRunning
            case .waiting: return entry.needsYou
            case .unread: return entry.isUnread
            }
        }
    }

    private var activeRecallClient: (any ConversationRecallClientProtocol)? {
        recallClientOverride ?? connection.state.workspace?.conversationRecallClient()
    }

    private var workspace: WorkspaceClient? {
        workspaceOverride ?? connection.state.workspace
    }

    private var isConnected: Bool {
        connection.state.activeProfile != nil && !connection.state.requiresRepair
    }

    private var remoteProjectId: String? {
        projectId == Self.projectlessFilterId ? nil : projectId
    }

    private var hasActiveFilter: Bool {
        statusFilter != .all || projectId != nil || provider != nil || ownerOnly || includeArchived
    }

    private var request: Request {
        Request(
            session: WorkspaceRequest(connection.state),
            query: text.trimmingCharacters(in: .whitespacesAndNewlines),
            project: remoteProjectId,
            cursor: cursor,
            ownerOnly: ownerOnly,
            includeArchived: includeArchived,
            generation: generation
        )
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let projects = store.state.projects
        let projectless = store.state.projectlessSessions
        let selectedProjectName: String? = {
            if projectId == Self.projectlessFilterId { return "일반 · 총괄" }
            return projects.first { $0.id == projectId }?.name
        }()
        let projection = ProjectSessionProjection.build(
            projects: projects,
            projectlessSessions: projectless,
            notifications: workspaceContext.notifications,
            approvals: workspaceContext.approvals,
            query: request.query,
            filter: statusFilter,
            readNotificationIds: workspaceContext.readNotificationIds,
            lastReadAt: workspaceContext.lastReadAt
        )
        let allEntries = ProjectSessionProjection.build(
            projects: projects,
            projectlessSessions: projectless,
            notifications: workspaceContext.notifications,
            approvals: workspaceContext.approvals,
            query: "",
            filter: .all,
            readNotificationIds: workspaceContext.readNotificationIds,
            lastReadAt: workspaceContext.lastReadAt
        ).items
        let entryBySessionId = Dictionary(
            allEntries.map { ($0.session.id, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        let projectlessIds = Set(projectless.map(\.id))
        let allSessionsById = Dictionary(
            (projects.flatMap(\.sessions) + projectless).map { ($0.id, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        let providers = Set(allEntries.compactMap(\.session.provider)).sorted()
        let filteredEntries = projection.items.filter { entry in
            matchesProject(entry.session.projectId) && (provider == nil || provider == entry.session.provider)
        }
        let filteredHits = Self.filterHits(
            hits,
            entryBySessionId: entryBySessionId,
            includeArchived: includeArchived,
            projectId: projectId,
            provider: provider,
            statusFilter: statusFilter
        )
        NavigationStack {
            VStack(spacing: 0) {
                searchHeader(palette: palette)
                if connection.state.requiresRepair {
                    NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("transcript-search-expired-note")
                }
                if ownerOnly {
                    ownerResultsList(
                        selectedProjectName: selectedProjectName,
                        sessions: allSessionsById,
                        projects: projects,
                        projectlessIds: projectlessIds,
                        palette: palette
                    )
                } else {
                    resultsList(
                        entries: filteredEntries,
                        matches: filteredHits,
                        entryBySessionId: entryBySessionId,
                        projects: projects,
                        selectedProjectName: selectedProjectName,
                        palette: palette
                    )
                }
            }
            .background(palette.bg.ignoresSafeArea())
            #if os(iOS)
            .toolbar(.hidden, for: .navigationBar)
            #endif
            .navigationDestination(item: $opened) { target in
                if let searchHitHost {
                    SearchHitConversationScreen(target: target, host: searchHitHost, workspace: workspace)
                }
            }
            .sheet(isPresented: $showingFilters) {
                filterSheet(
                    projects: projects,
                    hasProjectless: !projectless.isEmpty || projects.contains { $0.sessions.contains { $0.projectId.isEmpty } },
                    providers: providers,
                    palette: palette
                )
                .presentationDetents([.medium, .large])
            }
            .sheet(item: Binding(
                get: { ownerViewModel.inspectingHit },
                set: { if $0 == nil { ownerViewModel.dismissSourceSheet() } }
            )) { hit in
                let matchedSession = allSessionsById[hit.sessionId]
                let matchedProject = resolveOwnerProject(for: hit, session: matchedSession, projects: projects)
                let resolvedProjectId = resolvedOwnerProjectId(for: hit, session: matchedSession)
                let resolvedProjectName = matchedProject?.name ?? (resolvedProjectId.isEmpty ? "일반" : resolvedProjectId)
                OwnerSourceDetailSheet(
                    viewModel: ownerViewModel,
                    hit: hit,
                    projectName: resolvedProjectName,
                    sessionTitle: matchedSession.map(ProjectSessionProjection.displayTitle(for:)),
                    canQuoteOnce: onQuoteOnce != nil,
                    isConnected: isConnected,
                    requiresRepair: connection.state.requiresRepair,
                    scope: connection.state.activeProfile?.scope,
                    client: activeRecallClient,
                    onQuoteOnce: { source in
                        onQuoteOnce?(source)
                        dismiss()
                    },
                    onApprovedMemory: onApprovedMemory,
                    onUnauthorized: { connection.send(.sessionUnauthorized) }
                )
            }
            .onAppear {
                if !text.isEmpty {
                    Task { @MainActor in
                        searchFocused = true
                    }
                }
            }
            .onChange(of: text) { _, _ in restart() }
            .onChange(of: projectId) { _, _ in restart() }
            .onChange(of: ownerOnly) { _, _ in restart() }
            .onChange(of: includeArchived) { _, _ in restart() }
            .onChange(of: store.state.projects) { _, rows in
                if let projectId, projectId != Self.projectlessFilterId, !rows.contains(where: { $0.id == projectId }) {
                    self.projectId = nil
                }
            }
            .onChange(of: request.session) { _, _ in
                ownerViewModel.resetForConnectionChange(
                    hostId: connection.state.activeProfile?.id,
                    canEditWorkspace: connection.state.canEditWorkspace
                )
                dismiss()
            }
            .task(id: request) { await load(request) }
        }
    }

    private func matchesProject(_ sessionProjectId: String) -> Bool {
        Self.matchesProjectId(sessionProjectId, filter: projectId)
    }

    private func resolvedOwnerProjectId(for hit: OwnerTranscriptSearchHit, session: ProjectSessionSummary?) -> String {
        if let raw = hit.projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !raw.isEmpty {
            return raw
        }
        return session?.projectId.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }

    private func matchesOwnerHit(
        _ hit: OwnerTranscriptSearchHit,
        session: ProjectSessionSummary?,
        projectlessIds: Set<String>
    ) -> Bool {
        let resolvedProjectId = resolvedOwnerProjectId(for: hit, session: session)
        guard matchesProject(resolvedProjectId) else { return false }
        if projectId == Self.projectlessFilterId {
            if projectlessIds.contains(hit.sessionId) {
                return true
            }
            return session?.projectId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == true
        }
        return true
    }

    private func resolveOwnerProject(
        for hit: OwnerTranscriptSearchHit,
        session: ProjectSessionSummary?,
        projects: [ProjectSummary]
    ) -> ProjectSummary? {
        let resolvedProjectId = resolvedOwnerProjectId(for: hit, session: session)
        if !resolvedProjectId.isEmpty {
            return projects.first { $0.id == resolvedProjectId }
        }
        if let session {
            return ProjectSessionProjection.projectlessPlaceholder(for: session)
        }
        return nil
    }

    private func searchHeader(palette: AgentFlowPalette) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                Button {
                    dismiss()
                } label: {
                    Image(systemName: "chevron.backward")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .keyboardShortcut(.cancelAction)
                .accessibilityLabel("뒤로")
                .accessibilityIdentifier("transcript-search-back")

                Text("검색")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("transcript-search-title")

                Button {
                    searchFocused = false
                    showingFilters = true
                } label: {
                    ZStack(alignment: .topTrailing) {
                        Image(systemName: "line.3.horizontal.decrease")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: hasActiveFilter ? .semibold : .medium))
                            .foregroundStyle(palette.fg)
                            .frame(width: 44, height: 44)
                        if hasActiveFilter {
                            Circle()
                                .fill(palette.fg)
                                .frame(width: 6, height: 6)
                                .offset(x: -10, y: 10)
                                .accessibilityHidden(true)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(hasActiveFilter ? "필터, 적용 중" : "필터")
                .accessibilityIdentifier("transcript-search-filter-button")
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)

            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
                TextField(ownerOnly ? "내가 보낸 이전 지시 검색" : "검색", text: $text)
                    .font(AgentFlowFont.ui)
                    .textFieldStyle(.plain)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .focused($searchFocused)
                    .submitLabel(.search)
                    .onSubmit(restart)
                    .accessibilityLabel(ownerOnly ? "내가 보낸 이전 지시 검색" : "검색")
                    .accessibilityIdentifier("transcript-search-input")
                if !text.isEmpty {
                    Button {
                        text = ""
                        searchFocused = true
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm))
                            .foregroundStyle(palette.fg3)
                            .frame(width: 32, height: 32)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("검색어 지우기")
                }
            }
            .padding(.leading, AgentFlowSpace.u3)
            .padding(.trailing, text.isEmpty ? AgentFlowSpace.u3 : AgentFlowSpace.u1)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, maxHeight: AgentFlowComponentSize.composerButton)
            .background(searchFocused ? palette.s2 : palette.s1, in: Capsule(style: .continuous))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowSpace.u2)
        }
        .background(palette.bg)
    }

    private func filterSheet(
        projects: [ProjectSummary],
        hasProjectless: Bool,
        providers: [String],
        palette: AgentFlowPalette
    ) -> some View {
        NaraSheet(
            title: "필터",
            onClose: { showingFilters = false },
            footerTitle: hasActiveFilter ? "필터 초기화" : nil,
            onFooterAction: hasActiveFilter ? {
                statusFilter = .all
                projectId = nil
                provider = nil
                ownerOnly = false
                includeArchived = false
            } : nil,
            backgroundColor: palette.bg
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                if !ownerOnly {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("상태")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        LazyVGrid(
                            columns: Array(repeating: GridItem(.flexible(), spacing: AgentFlowSpace.u1), count: 4),
                            spacing: AgentFlowSpace.u1
                        ) {
                            ForEach(ProjectConversationFilter.allCases) { item in
                                let selected = statusFilter == item
                                Button {
                                    statusFilter = item
                                } label: {
                                    Text(item.label)
                                        .font(AgentFlowFont.xxs.weight(selected ? .semibold : .medium))
                                        .foregroundStyle(selected ? palette.fg : palette.fg3)
                                        .lineLimit(1)
                                        .frame(maxWidth: .infinity, minHeight: 44)
                                        .background(
                                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                                .fill(selected ? palette.sel : Color.clear)
                                        )
                                }
                                .buttonStyle(.plain)
                                .accessibilityAddTraits(selected ? .isSelected : [])
                                .accessibilityIdentifier("transcript-search-status-\(item.rawValue)")
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("프로젝트")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        filterOptionChip(title: "모든 프로젝트", selected: projectId == nil, palette: palette) {
                            projectId = nil
                        }
                        if hasProjectless {
                            filterOptionChip(
                                title: "일반 · 총괄",
                                selected: projectId == Self.projectlessFilterId,
                                palette: palette
                            ) {
                                projectId = Self.projectlessFilterId
                            }
                        }
                        ForEach(projects) { project in
                            filterOptionChip(
                                title: project.name,
                                selected: projectId == project.id,
                                palette: palette
                            ) {
                                projectId = project.id
                            }
                        }
                    }
                }

                if !ownerOnly && !providers.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("프로바이더")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                            filterOptionChip(title: "전체", selected: provider == nil, palette: palette) {
                                provider = nil
                            }
                            ForEach(providers, id: \.self) { name in
                                filterOptionChip(
                                    title: providerDirectory.name(for: name),
                                    selected: provider == name,
                                    providerId: name,
                                    palette: palette
                                ) {
                                    provider = name
                                }
                            }
                        }
                    }
                }

                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("검색 범위")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    Button {
                        ownerOnly.toggle()
                    } label: {
                        filterChipLabel(
                            title: "내 지시만",
                            systemImage: ownerOnly ? "checkmark.circle.fill" : "person.crop.circle",
                            active: ownerOnly,
                            palette: palette
                        )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("내 지시만")
                    .accessibilityHint("내가 직접 보낸 메시지만 찾습니다")
                    .accessibilityIdentifier("transcript-search-owner-filter")
                    Toggle(isOn: $includeArchived) {
                        Text("보관됨 포함")
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                    }
                    .tint(palette.fg2)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .accessibilityIdentifier("transcript-search-include-archived")
                }
            }
            .padding(.top, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func filterOptionChip(
        title: String,
        selected: Bool,
        providerId: String? = nil,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                if let providerId, ProviderBrandResolver.resolve(providerId: providerId, displayName: title) != nil {
                    ProviderBrandBadge(
                        providerId: providerId,
                        displayName: title,
                        size: 16,
                        showTile: false
                    )
                }
                Text(title)
                    .font(AgentFlowFont.xxs.weight(selected ? .semibold : .medium))
                    .foregroundStyle(selected ? palette.fg : palette.fg2)
                    .lineLimit(1)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: 36)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(selected ? palette.sel : Color.clear)
            )
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }

    private func filterChipLabel(
        title: String,
        systemImage: String,
        active: Bool = false,
        palette: AgentFlowPalette
    ) -> some View {
        Label(title, systemImage: systemImage)
            .font(AgentFlowFont.xxs.weight(active ? .semibold : .medium))
            .foregroundStyle(active ? palette.fg : palette.fg2)
            .lineLimit(2)
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(active ? palette.sel : Color.clear)
            )
    }

    @ViewBuilder
    private func ownerResultsList(
        selectedProjectName: String?,
        sessions: [String: ProjectSessionSummary],
        projects: [ProjectSummary],
        projectlessIds: Set<String>,
        palette: AgentFlowPalette
    ) -> some View {
        let filteredOwnerHits = ownerViewModel.hits.filter { hit in
            matchesOwnerHit(hit, session: sessions[hit.sessionId], projectlessIds: projectlessIds)
        }
        List {
            if request.query.isEmpty {
                Text(Self.ownerEmptyPromptText(projectName: selectedProjectName))
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .listRowBackground(palette.s1)
                    .accessibilityIdentifier("transcript-search-owner-empty-prompt")
            } else {
                ForEach(filteredOwnerHits) { hit in
                    let matchedSession = sessions[hit.sessionId]
                    let matchedProject = resolveOwnerProject(for: hit, session: matchedSession, projects: projects)
                    let resolvedProjectId = resolvedOwnerProjectId(for: hit, session: matchedSession)
                    let projectLabel = matchedProject?.name ?? (resolvedProjectId.isEmpty ? "일반" : resolvedProjectId)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            KindTag(hit.authorLabelKo)
                            KindTag(hit.visibilityLabelKo)
                            Spacer(minLength: 0)
                        }
                        Text("\(projectLabel) · \(matchedSession.map(ProjectSessionProjection.displayTitle(for:)) ?? hit.sessionId)")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                        Text(hit.createdAt)
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg3)
                        Text(hit.snippet)
                            .lineLimit(5)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        HStack(spacing: AgentFlowSpace.u2) {
                            Button {
                                Task {
                                    await ownerViewModel.inspectSource(
                                        hit: hit,
                                        client: activeRecallClient,
                                        isConnected: isConnected,
                                        requiresRepair: connection.state.requiresRepair,
                                        scope: connection.state.activeProfile?.scope,
                                        onUnauthorized: { connection.send(.sessionUnauthorized) }
                                    )
                                }
                            } label: {
                                Text("원문 확인")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.accent)
                                    .padding(.horizontal, AgentFlowSpace.u3)
                                    .frame(minHeight: 44)
                                    .background(
                                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                            .fill(palette.s2)
                                    )
                            }
                            .buttonStyle(.plain)
                            .accessibilityIdentifier("recall-hit-inspect-\(hit.itemId)")

                            if let matchedSession, let matchedProject, onQuoteOnce == nil {
                                Button {
                                    show(matchedSession, matchedProject, itemId: hit.itemId)
                                } label: {
                                    Text("대화 열기")
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(palette.fg2)
                                        .padding(.horizontal, AgentFlowSpace.u3)
                                        .frame(minHeight: 44)
                                        .background(
                                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                                .fill(palette.s2)
                                        )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.vertical, AgentFlowSpace.u1)
                    .listRowSeparator(.hidden)
                    .listRowBackground(Color.clear)
                }

                if ownerViewModel.isLoadingSearch {
                    ProgressView("내 지시 검색 중").listRowBackground(palette.s1)
                } else if let blockReason = ownerViewModel.searchBlockReason {
                    EmptyStateCard(
                        title: "이전 지시를 찾지 못했습니다",
                        detail: blockReason.userFacingMessageKo,
                        actionTitle: "다시 검색",
                        action: restart
                    )
                    .listRowBackground(Color.clear)
                    .accessibilityIdentifier("transcript-search-owner-error")
                } else if filteredOwnerHits.isEmpty {
                    Text("일치하는 내 지시가 없습니다.")
                        .foregroundStyle(palette.fg3)
                        .listRowBackground(palette.s1)
                        .accessibilityIdentifier("transcript-search-owner-no-results")
                }

                if let nextCursor = ownerViewModel.nextCursor,
                   !ownerViewModel.isLoadingSearch,
                   ownerViewModel.searchBlockReason == nil {
                    Button("결과 더 보기") { cursor = nextCursor }
                        .listRowBackground(palette.s1)
                        .accessibilityIdentifier("transcript-search-owner-load-more")
                }
            }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .scrollDismissesKeyboard(.interactively)
    }

    @ViewBuilder
    private func resultsList(
        entries: [PrioritizedProjectSession],
        matches: [TranscriptPage.Hit],
        entryBySessionId: [String: PrioritizedProjectSession],
        projects: [ProjectSummary],
        selectedProjectName: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let now = Date()
        List {
            ForEach(entries) { entry in
                Button {
                    searchFocused = false
                    open(entry.session, entry.project)
                } label: {
                    searchConversationRow(
                        projectBadge: entry.project.name,
                        title: ProjectSessionProjection.displayTitle(for: entry.session),
                        snippet: nil,
                        entry: entry,
                        now: now,
                        palette: palette
                    )
                }
                .buttonStyle(.plain)
                .listRowInsets(EdgeInsets())
                .listRowSeparator(.hidden)
                .listRowBackground(Color.clear)
                .accessibilityIdentifier("transcript-search-session-\(entry.session.id)")
            }

            if !request.query.isEmpty {
                ForEach(matches) { hit in
                    if let entry = entryBySessionId[hit.sessionId] {
                        Button {
                            searchFocused = false
                            show(entry.session, entry.project, itemId: hit.itemId)
                        } label: {
                            searchConversationRow(
                                projectBadge: entry.project.name,
                                title: ProjectSessionProjection.displayTitle(for: entry.session),
                                snippet: hit.snippet,
                                entry: entry,
                                now: now,
                                palette: palette
                            )
                        }
                        .buttonStyle(.plain)
                        .listRowInsets(EdgeInsets())
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                        .accessibilityIdentifier("transcript-search-hit-\(hit.itemId)")
                    } else {
                        let resolvedProjectId = remoteProjectId ?? ""
                        let resolvedProject = projects.first(where: { $0.id == resolvedProjectId }) ?? ProjectSummary(
                            id: resolvedProjectId,
                            name: selectedProjectName ?? "보관됨",
                            path: "",
                            activeSessions: 0,
                            needsYouCount: 0,
                            cardState: .idle,
                            sessions: []
                        )
                        let archivedSession = ProjectSessionSummary(
                            id: hit.sessionId,
                            projectId: resolvedProjectId,
                            title: "보관된 대화",
                            status: "archived",
                            archivedAt: "archived"
                        )
                        Button {
                            searchFocused = false
                            show(archivedSession, resolvedProject, itemId: hit.itemId)
                        } label: {
                            archivedSearchHitRow(
                                projectBadge: selectedProjectName ?? "보관됨",
                                snippet: hit.snippet,
                                palette: palette
                            )
                        }
                        .buttonStyle(.plain)
                        .listRowInsets(EdgeInsets())
                        .listRowSeparator(.hidden)
                        .listRowBackground(Color.clear)
                        .accessibilityIdentifier("transcript-search-hit-\(hit.itemId)")
                    }
                }
            }

            if loading {
                HStack(spacing: AgentFlowSpace.u2) {
                    ProgressView().controlSize(.small)
                    Text("검색 중")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
                .listRowInsets(EdgeInsets())
                .listRowBackground(Color.clear)
            } else if let failure {
                EmptyStateCard(title: "검색하지 못했습니다", detail: failure, actionTitle: "다시 검색", action: restart)
                    .listRowBackground(Color.clear)
            } else if entries.isEmpty && (request.query.isEmpty || matches.isEmpty) {
                Text(next == nil ? "검색 결과가 없습니다." : "이 페이지에는 조건에 맞는 대화가 없습니다.")
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u4)
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
            }

            if let next, !loading, failure == nil, !request.query.isEmpty {
                Button("결과 더 보기") { cursor = next }
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.vertical, AgentFlowSpace.u3)
                    .listRowInsets(EdgeInsets())
                    .listRowBackground(Color.clear)
            }
        }
        .listStyle(.plain)
        .scrollContentBackground(.hidden)
        .scrollDismissesKeyboard(.interactively)
    }

    private func archivedSearchHitRow(
        projectBadge: String,
        snippet: String,
        palette: AgentFlowPalette
    ) -> some View {
        HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(projectBadge)
                    .font(AgentFlowFont.xxxs.weight(.medium))
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u0_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(palette.s2)
                    )
                Text("보관된 대화")
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                if !snippet.isEmpty {
                    Text(snippet)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(3)
                        .multilineTextAlignment(.leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            Text("보관됨")
                .font(AgentFlowFont.xxxs.monospacedDigit())
                .foregroundStyle(palette.fg3)
                .lineLimit(1)
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u3)
        .contentShape(Rectangle())
    }

    private func searchConversationRow(
        projectBadge: String,
        title: String,
        snippet: String?,
        entry: PrioritizedProjectSession,
        now: Date,
        palette: AgentFlowPalette
    ) -> some View {
        let statusText: String = {
            if entry.needsYou { return "답 기다림" }
            if entry.isRunning { return "진행 중" }
            if let updatedAt = entry.session.updatedAt {
                return RelativeAge.label(from: updatedAt, now: now)
            }
            return ""
        }()
        return HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(projectBadge)
                    .font(AgentFlowFont.xxxs.weight(.medium))
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u0_5)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(palette.s2)
                    )
                HStack(spacing: AgentFlowSpace.u1) {
                    if entry.session.isPinned {
                        Image(systemName: "pin.fill")
                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                            .accessibilityLabel("고정됨")
                            .accessibilityIdentifier("transcript-search-pin-badge-\(entry.session.id)")
                    }
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.medium))
                        .foregroundStyle(palette.fg)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                if let snippet, !snippet.isEmpty {
                    Text(snippet)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(3)
                        .multilineTextAlignment(.leading)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            HStack(spacing: AgentFlowSpace.u2) {
                if !statusText.isEmpty {
                    Text(statusText)
                        .font(AgentFlowFont.xxxs.monospacedDigit())
                        .foregroundStyle(entry.needsYou ? palette.accent : palette.fg3)
                        .lineLimit(1)
                }
                if let provider = entry.session.provider {
                    NaraUsageProviderBadge(name: providerDirectory.name(for: provider), providerId: provider, showTile: false)
                }
            }
        }
        .padding(.horizontal, AgentFlowSpace.u4)
        .padding(.vertical, AgentFlowSpace.u3)
        .contentShape(Rectangle())
    }

    private func show(_ session: ProjectSessionSummary, _ project: ProjectSummary, itemId: String) {
        guard searchHitHost != nil else { return open(session, project) }
        opened = SearchHitTarget(
            sessionId: session.id,
            itemId: itemId,
            projectId: project.id,
            projectName: project.name,
            title: ProjectSessionProjection.displayTitle(for: session)
        )
    }

    private func restart() {
        hits.removeAll()
        ownerViewModel.clearResults()
        cursor = nil
        next = nil
        failure = nil
        generation += 1
    }

    private func load(_ key: Request) async {
        guard !key.query.isEmpty else {
            loading = false
            ownerViewModel.clearResults()
            return
        }
        guard Self.canRunQuery(requiresRepair: connection.state.requiresRepair) else {
            loading = false
            return
        }
        if key.ownerOnly {
            if key.cursor == nil {
                try? await Task.sleep(for: .milliseconds(300))
                guard key == request, !Task.isCancelled else { return }
            }
            await ownerViewModel.search(
                query: key.query,
                projectId: key.project,
                includeArchived: key.includeArchived,
                cursor: key.cursor,
                client: activeRecallClient,
                isConnected: isConnected,
                requiresRepair: connection.state.requiresRepair,
                scope: connection.state.activeProfile?.scope,
                onUnauthorized: { connection.send(.sessionUnauthorized) }
            )
            return
        }
        loading = true
        defer { if key == request { loading = false } }
        do {
            if key.cursor == nil { try await Task.sleep(for: .milliseconds(300)) }
            guard let workspace else { throw DomainError.noActiveProfile }
            let page = try await workspace.search(
                key.query,
                projectId: key.project,
                cursor: key.cursor,
                includeArchived: key.includeArchived
            )
            guard key == request, !Task.isCancelled else { return }
            var seen = Set(hits.map(\.id))
            hits.append(contentsOf: page.hits.filter { seen.insert($0.id).inserted })
            next = page.nextCursor == key.cursor ? nil : page.nextCursor
        } catch {
            guard key == request, key.session.accepts(connection, error: error) else { return }
            failure = (error as? DomainError)?.userFacingMessageKo ?? "Nara 연결을 확인하세요."
        }
    }
}
