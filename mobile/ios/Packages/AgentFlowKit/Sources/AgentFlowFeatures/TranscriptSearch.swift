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
        let generation: Int
    }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    let store: ProjectsStore
    let connection: ConnectionStore
    let open: (ProjectSessionSummary, ProjectSummary) -> Void
    @State private var text = ""
    @State private var projectId: String?
    @State private var provider: String?
    @State private var cursor: String?
    @State private var next: String?
    @State private var generation = 0
    @State private var hits: [TranscriptPage.Hit] = []
    @State private var loading = false
    @State private var failure: String?
    @State private var chooser = false

    nonisolated static func emptyPromptText(projectName: String?) -> String {
        if let name = projectName?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty {
            return "\(name)의 보관하지 않은 대화에서 검색합니다."
        }
        return "모든 프로젝트의 보관하지 않은 대화에서 검색합니다."
    }

    private var request: Request {
        Request(session: WorkspaceRequest(connection.state), query: text.trimmingCharacters(in: .whitespacesAndNewlines), project: projectId, cursor: cursor, generation: generation)
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let projects = store.state.projects
        let selectedProjectName = projects.first { $0.id == projectId }?.name
        let sessions = ProjectDirectory(projects).activeSessions
        let providers = Set(sessions.values.compactMap(\.provider)).sorted()
        let matches = hits.filter { hit in
            guard let session = sessions[hit.sessionId] else { return false }
            return (projectId == nil || session.projectId == projectId) && (provider == nil || provider == session.provider)
        }
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                WorkspaceSearchField(text: $text, prompt: "대화 내용 검색", submit: restart)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.top, AgentFlowSpace.u2)
                filterBar(selectedProjectName: selectedProjectName, providers: providers, palette: palette)
                resultsList(
                    selectedProjectName: selectedProjectName,
                    matches: matches,
                    sessions: sessions,
                    projects: projects,
                    palette: palette
                )
            }
            .screenBackground(palette)
            .navigationTitle("전체 검색")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("닫기") { dismiss() }.keyboardShortcut(.cancelAction) } }
            .sheet(isPresented: $chooser) {
                ProjectChooser(store: store, connection: connection, selected: projectId, home: false) { projectId = $0?.id }
            }
            .onChange(of: text) { _, _ in restart() }
            .onChange(of: projectId) { _, _ in restart() }
            .onChange(of: store.state.projects) { _, rows in
                if let projectId, !rows.contains(where: { $0.id == projectId }) { self.projectId = nil }
                restart()
            }
            .onChange(of: request.session) { _, _ in dismiss() }
            .task(id: request) { await load(request) }
        }
    }

    @ViewBuilder
    private func filterBar(selectedProjectName: String?, providers: [String], palette: AgentFlowPalette) -> some View {
        AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
            Button { chooser = true } label: {
                filterChipLabel(title: selectedProjectName ?? "모든 프로젝트", systemImage: "folder", palette: palette)
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("transcript-search-project-filter")
            Menu {
                Button("모든 제공자") { provider = nil }
                ForEach(providers, id: \.self) { name in Button(name) { provider = name } }
            } label: {
                filterChipLabel(title: provider ?? "모든 제공자", systemImage: "line.3.horizontal.decrease.circle", palette: palette)
            }
            .accessibilityIdentifier("transcript-search-provider-filter")
        }
        .padding(.horizontal, AgentFlowSpace.u4)
    }

    private func filterChipLabel(title: String, systemImage: String, palette: AgentFlowPalette) -> some View {
        Label(title, systemImage: systemImage)
            .font(AgentFlowFont.xxs.weight(.medium))
            .foregroundStyle(palette.fg)
            .lineLimit(2)
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s1))
            .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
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
                        Button { open(session, project) } label: {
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

    private func restart() {
        hits.removeAll()
        cursor = nil
        next = nil
        failure = nil
        generation += 1
    }

    private func load(_ key: Request) async {
        guard !key.query.isEmpty else { loading = false; return }
        loading = true
        defer { if key == request { loading = false } }
        do {
            if key.cursor == nil { try await Task.sleep(for: .milliseconds(300)) }
            guard let workspace = connection.state.workspace else { throw DomainError.noActiveProfile }
            let page = try await workspace.search(key.query, projectId: key.project, cursor: key.cursor)
            guard key == request, !Task.isCancelled else { return }
            var seen = Set(hits.map(\.id))
            hits.append(contentsOf: page.hits.filter { seen.insert($0.id).inserted })
            next = page.nextCursor == key.cursor ? nil : page.nextCursor
        } catch {
            guard key == request, key.session.accepts(connection, error: error) else { return }
            failure = (error as? DomainError)?.userFacingMessageKo ?? "Desk 연결을 확인하세요."
        }
    }
}
