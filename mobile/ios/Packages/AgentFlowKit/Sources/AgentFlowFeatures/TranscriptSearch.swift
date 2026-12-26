import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct TranscriptSearch: View {
    private struct Request: Equatable {
        let session: WorkspaceRequest
        let query: String
        let project: String?
        let cursor: String?
        let ownerOnly: Bool
        let generation: Int
    }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.searchHitHost) private var searchHitHost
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
    @State private var ownerOnly: Bool
    @State private var cursor: String?
    @State private var next: String?
    @State private var generation = 0
    @State private var hits: [TranscriptPage.Hit] = []
    @State private var loading = false
    @State private var failure: String?
    @State private var chooser = false
    @State private var ownerViewModel: OwnerRecallSearchViewModel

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
        self.initialProjectId = initialProjectId
        self.initialOwnerOnly = initialOwnerOnly
        self.recallClientOverride = recallClientOverride
        self.onQuoteOnce = onQuoteOnce
        self.onApprovedMemory = onApprovedMemory
        self.open = open
        self.workspaceOverride = workspaceOverride
        self._text = State(initialValue: initialQuery)
        self._projectId = State(initialValue: initialProjectId)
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

    private var activeRecallClient: (any ConversationRecallClientProtocol)? {
        recallClientOverride ?? connection.state.workspace?.conversationRecallClient()
    }

    private var workspace: WorkspaceClient? {
        workspaceOverride ?? connection.state.workspace
    }

    private var isConnected: Bool {
        connection.state.activeProfile != nil && !connection.state.requiresRepair
    }

    private var request: Request {
        Request(
            session: WorkspaceRequest(connection.state),
            query: text.trimmingCharacters(in: .whitespacesAndNewlines),
            project: projectId,
            cursor: cursor,
            ownerOnly: ownerOnly,
            generation: generation
        )
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let projects = store.state.projects
        let selectedProjectName = projects.first { $0.id == projectId }?.name
        let sessions = ProjectDirectory(projects).activeSessions
        let allSessionsById = Dictionary(
            projects.flatMap(\.sessions).map { ($0.id, $0) },
            uniquingKeysWith: { first, _ in first }
        )
        let providers = Set(sessions.values.compactMap(\.provider)).sorted()
        let matches = hits.filter { hit in
            guard let session = sessions[hit.sessionId] else { return false }
            return (projectId == nil || session.projectId == projectId) && (provider == nil || provider == session.provider)
        }
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                WorkspaceSearchField(
                    text: $text,
                    prompt: ownerOnly ? "내가 보낸 이전 지시 검색" : "대화 내용 검색",
                    submit: restart
                )
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                if connection.state.requiresRepair {
                    NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .accessibilityIdentifier("transcript-search-expired-note")
                }
                filterBar(selectedProjectName: selectedProjectName, providers: providers, palette: palette)
                if ownerOnly {
                    ownerResultsList(
                        selectedProjectName: selectedProjectName,
                        sessions: allSessionsById,
                        projects: projects,
                        palette: palette
                    )
                } else {
                    resultsList(
                        selectedProjectName: selectedProjectName,
                        matches: matches,
                        sessions: sessions,
                        projects: projects,
                        palette: palette
                    )
                }
            }
            .screenBackground(palette)
            .navigationDestination(item: $opened) { target in
                if let searchHitHost {
                    SearchHitConversationScreen(target: target, host: searchHitHost, workspace: workspace)
                }
            }
            .navigationTitle(ownerOnly ? "이전 지시 찾기" : "전체 검색")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("닫기") { dismiss() }.keyboardShortcut(.cancelAction) } }
            .sheet(isPresented: $chooser) {
                ProjectChooser(store: store, connection: connection, selected: projectId, home: false) { projectId = $0?.id }
            }
            .sheet(item: Binding(
                get: { ownerViewModel.inspectingHit },
                set: { if $0 == nil { ownerViewModel.dismissSourceSheet() } }
            )) { hit in
                let matchedSession = allSessionsById[hit.sessionId]
                let matchedProject = projects.first { $0.id == (hit.projectId ?? matchedSession?.projectId) }
                OwnerSourceDetailSheet(
                    viewModel: ownerViewModel,
                    hit: hit,
                    projectName: matchedProject?.name,
                    sessionTitle: matchedSession?.title,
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
            .onChange(of: text) { _, _ in restart() }
            .onChange(of: projectId) { _, _ in restart() }
            .onChange(of: ownerOnly) { _, _ in restart() }
            .onChange(of: store.state.projects) { _, rows in
                if let projectId, !rows.contains(where: { $0.id == projectId }) { self.projectId = nil }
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

    @ViewBuilder
    private func filterBar(selectedProjectName: String?, providers: [String], palette: AgentFlowPalette) -> some View {
        AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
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

            Button { chooser = true } label: {
                filterChipLabel(title: selectedProjectName ?? "모든 프로젝트", systemImage: "folder", active: projectId != nil, palette: palette)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("transcript-search-project-filter")

            if !ownerOnly {
                Menu {
                    Button("모든 제공자") { provider = nil }
                    ForEach(providers, id: \.self) { name in Button(name) { provider = name } }
                } label: {
                    filterChipLabel(title: provider ?? "모든 제공자", systemImage: "line.3.horizontal.decrease.circle", active: provider != nil, palette: palette)
                }
                .accessibilityIdentifier("transcript-search-provider-filter")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u4)
    }

    private func filterChipLabel(
        title: String,
        systemImage: String,
        active: Bool = false,
        palette: AgentFlowPalette
    ) -> some View {
        Label(title, systemImage: systemImage)
            .font(AgentFlowFont.xxs.weight(.medium))
            .foregroundStyle(active ? palette.accent : palette.fg)
            .lineLimit(2)
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s1))
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .strokeBorder(active ? palette.accent : palette.line, lineWidth: AgentFlowBorder.hairline)
            )
    }

    @ViewBuilder
    private func ownerResultsList(
        selectedProjectName: String?,
        sessions: [String: ProjectSessionSummary],
        projects: [ProjectSummary],
        palette: AgentFlowPalette
    ) -> some View {
        List {
            if request.query.isEmpty {
                Text(Self.ownerEmptyPromptText(projectName: selectedProjectName))
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .listRowBackground(palette.s1)
                    .accessibilityIdentifier("transcript-search-owner-empty-prompt")
            } else {
                ForEach(ownerViewModel.hits) { hit in
                    let matchedSession = sessions[hit.sessionId]
                    let matchedProject = projects.first { $0.id == (hit.projectId ?? matchedSession?.projectId) }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            KindTag(hit.authorLabelKo)
                            KindTag(hit.visibilityLabelKo)
                            Spacer(minLength: 0)
                        }
                        Text("\(matchedProject?.name ?? hit.projectId ?? "프로젝트") · \(matchedSession?.title ?? hit.sessionId)")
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
                    .listRowBackground(palette.s1)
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
                } else if ownerViewModel.hits.isEmpty {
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
        .scrollContentBackground(.hidden)
        .scrollDismissesKeyboard(.interactively)
    }

    @ViewBuilder
    private func resultsList(
        selectedProjectName: String?,
        matches: [TranscriptPage.Hit],
        sessions: [String: ProjectSessionSummary],
        projects: [ProjectSummary],
        palette: AgentFlowPalette
    ) -> some View {
        List {
            if request.query.isEmpty {
                Text(Self.emptyPromptText(projectName: selectedProjectName))
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg3)
                    .listRowBackground(palette.s1)
                    .accessibilityIdentifier("transcript-search-empty-prompt")
            } else {
                ForEach(matches) { hit in
                    if let session = sessions[hit.sessionId], let project = projects.first(where: { $0.id == session.projectId }) {
                        Button { show(session, project, itemId: hit.itemId) } label: {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                Text(project.name).font(.caption).foregroundStyle(palette.fg3)
                                Text(session.title).font(.headline).foregroundStyle(palette.fg)
                                Text(hit.snippet).lineLimit(5).font(.body).foregroundStyle(palette.fg2)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .listRowBackground(palette.s1)
                        .accessibilityIdentifier("transcript-search-hit-\(hit.itemId)")
                    }
                }
                if loading { ProgressView("검색 중").listRowBackground(palette.s1) }
                else if let failure {
                    EmptyStateCard(title: "검색하지 못했습니다", detail: failure, actionTitle: "다시 검색", action: restart)
                        .listRowBackground(Color.clear)
                } else if matches.isEmpty {
                    Text(next == nil ? "검색 결과가 없습니다." : "이 페이지에는 조건에 맞는 대화가 없습니다.")
                        .foregroundStyle(palette.fg3)
                        .listRowBackground(palette.s1)
                }
                if let next, !loading, failure == nil {
                    Button("결과 더 보기") { cursor = next }
                        .listRowBackground(palette.s1)
                }
            }
        }
        .scrollContentBackground(.hidden)
        .scrollDismissesKeyboard(.interactively)
    }

    private func show(_ session: ProjectSessionSummary, _ project: ProjectSummary, itemId: String) {
        guard searchHitHost != nil else { return open(session, project) }
        opened = SearchHitTarget(
            sessionId: session.id,
            itemId: itemId,
            projectId: project.id,
            projectName: project.name,
            title: session.title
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
                includeArchived: true,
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
            let page = try await workspace.search(key.query, projectId: key.project, cursor: key.cursor)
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
