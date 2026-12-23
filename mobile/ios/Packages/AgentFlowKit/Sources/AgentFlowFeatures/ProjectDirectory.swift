import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import SwiftUI

struct ProjectDirectory {
    let pinned: [ProjectSummary]
    let recent: [ProjectSummary]
    let other: [ProjectSummary]
    private let projects: [ProjectSummary]

    init(_ projects: [ProjectSummary]) {
        self.projects = projects
        pinned = projects.filter { $0.pinned == true }
        recent = projects.filter { $0.pinned != true && $0.sessions.first?.updatedAt != nil }.sorted {
            ($0.sessions.first?.updatedAt ?? .distantPast) > ($1.sessions.first?.updatedAt ?? .distantPast)
        }
        other = projects.filter { $0.pinned != true && $0.sessions.first?.updatedAt == nil }
    }

    var activeSessions: [String: ProjectSessionSummary] {
        var result = [String: ProjectSessionSummary]()
        for project in projects {
            for session in project.sessions where !session.isArchived && session.projectId == project.id {
                result[session.id] = session
            }
        }
        return result
    }

    static func matches(_ projects: [ProjectSummary], query: String) -> [ProjectSummary] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return projects }
        return projects.filter { $0.name.localizedStandardContains(trimmed) || $0.path.localizedStandardContains(trimmed) }
    }
}

struct WorkspaceMatches {
    struct Conversation: Identifiable {
        struct ID: Hashable {
            let project: String
            let session: String
        }

        let project: ProjectSummary
        let session: ProjectSessionSummary

        var id: ID { ID(project: project.id, session: session.id) }
    }

    let projects: [ProjectSummary]
    let conversations: [Conversation]

    private static func activeConversations(_ directory: [ProjectSummary]) -> [Conversation] {
        directory.flatMap { project in
            project.sessions.compactMap { session -> Conversation? in
                guard session.projectId == project.id, !session.isArchived else { return nil }
                return Conversation(project: project, session: session)
            }
        }
    }

    static func recentConversations(_ directory: [ProjectSummary]) -> [Conversation] {
        activeConversations(directory).sorted {
            ($0.session.updatedAt ?? .distantPast) > ($1.session.updatedAt ?? .distantPast)
        }
    }

    init(_ directory: [ProjectSummary], query: String) {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let terms = trimmed.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !terms.isEmpty else {
            projects = []
            conversations = []
            return
        }
        func matches(_ value: String) -> Bool {
            terms.allSatisfy { value.localizedStandardContains($0) }
        }
        projects = directory.filter { matches($0.name) }
        let candidates = Self.activeConversations(directory).filter {
            matches($0.project.name + " " + $0.session.title)
        }
        let exact = candidates.filter { $0.session.title == trimmed }
        conversations = exact.isEmpty ? candidates : exact
    }
}

struct WorkspaceRequest: Equatable {
    private let profileId: String?
    private let pairingAttemptId: UInt64
    private let revision: Int

    init(_ state: ConnectionState, revision: Int = 0) {
        profileId = state.activeProfile?.id
        pairingAttemptId = state.pairingAttemptId
        self.revision = revision
    }

    @MainActor
    func accepts(_ connection: ConnectionStore, error: Error? = nil) -> Bool {
        guard !Task.isCancelled, self == WorkspaceRequest(connection.state, revision: revision) else { return false }
        if let error, case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
        return true
    }
}

extension ConnectionState {
    @MainActor var workspace: WorkspaceClient? {
        guard let activeProfile, !requiresRepair else { return nil }
        return Container.shared.liveRepository().workspace(for: activeProfile)
    }

    var canEditWorkspace: Bool {
        activeProfile?.scope == .standard && !requiresRepair && health?.ok != false
    }
}

@MainActor
@Observable
final class WorkspaceAction {
    private(set) var busy = false
    var failure: String?

    func run(_ connection: ConnectionStore, operation: @escaping @Sendable (WorkspaceClient) async throws -> Void, success: @escaping @MainActor () -> Void) {
        runResult(connection, operation: operation, success: { _ in success() })
    }

    func runResult<T: Sendable>(
        _ connection: ConnectionStore,
        operation: @escaping @Sendable (WorkspaceClient) async throws -> T,
        success: @escaping @MainActor (T) -> Void
    ) {
        guard !busy, connection.state.canEditWorkspace, let client = connection.state.workspace else { return }
        let request = WorkspaceRequest(connection.state)
        busy = true
        failure = nil
        Task {
            defer { busy = false }
            do {
                let value = try await operation(client)
                guard request.accepts(connection) else { return }
                success(value)
            } catch {
                guard request.accepts(connection, error: error) else { return }
                failure = (error as? DomainError)?.userFacingMessageKo ?? "변경 결과를 확인하지 못했습니다. 새로고침 후 다시 확인하세요."
            }
        }
    }
}

struct WorkspaceSearchField: View {
    @Environment(\.colorScheme) private var scheme
    @Binding var text: String
    let prompt: String
    let submit: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        HStack {
            Image(systemName: "magnifyingglass").accessibilityHidden(true)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .focused($focused)
                .submitLabel(.search)
                .onSubmit(submit)
                .accessibilityLabel(prompt)
            if !text.isEmpty {
                Button { text = ""; focused = true } label: {
                    Image(systemName: "xmark").frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("검색어 지우기")
            }
        }
        .padding(.leading, AgentFlowSpace.u3)
        .frame(minHeight: 46)
        .background(palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md).strokeBorder(palette.fieldBorder(focused: focused)))
    }
}

struct ProjectChooser: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    let store: ProjectsStore
    let connection: ConnectionStore
    let selected: String?
    let home: Bool
    var allowsAll = true
    let choose: (ProjectSummary?) -> Void
    @State private var query = ""
    @State private var adding = false
    @State private var registeredId: String?
    @State private var failure: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let matches = ProjectDirectory.matches(store.state.projects, query: query)
        let searching = !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                WorkspaceSearchField(text: $query, prompt: "프로젝트 검색") {
                    if matches.count == 1 { select(matches.first) }
                }
                Text("\(searching ? "검색 결과" : "프로젝트") \(matches.count)개")
                    .font(.subheadline).foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                ScrollViewReader { reader in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            if let message = failure ?? store.state.errorMessage {
                                EmptyStateCard(title: "프로젝트를 확인할 수 없습니다", detail: message, actionTitle: "다시 불러오기") {
                                    failure = nil
                                    store.send(.load)
                                }
                            }
                            if !searching {
                                if allowsAll { row(nil, palette: palette) }
                                let directory = ProjectDirectory(matches)
                                section("고정", directory.pinned, palette)
                                section("최근 대화", directory.recent, palette)
                                section("프로젝트", directory.other, palette)
                            } else if matches.isEmpty {
                                EmptyStateCard(title: "검색 결과가 없습니다", detail: "다른 이름이나 경로로 검색하세요.", actionTitle: "검색어 지우기") { query = "" }
                            } else {
                                ForEach(matches) { project in row(project, palette: palette) }
                            }
                        }
                        .padding(.bottom, AgentFlowSpace.u4)
                    }
                    .scrollDismissesKeyboard(.interactively)
                    .onAppear { if let selected { reader.scrollTo(selected, anchor: .center) } }
                    .onChange(of: query) { _, _ in
                        if searching, let first = matches.first { reader.scrollTo(first.id, anchor: .top) }
                        else { reader.scrollTo("", anchor: .top) }
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .screenBackground(palette)
            .navigationTitle(home ? "받는 곳" : "프로젝트 선택")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { dismiss() }.keyboardShortcut(.cancelAction)
                }
                ToolbarItem(placement: .primaryAction) {
                    if store.state.isLoading { ProgressView() }
                    else if connection.state.activeProfile != nil {
                        Button { adding = true } label: { Label("프로젝트 추가", systemImage: "plus") }
                    }
                }
            }
            .sheet(isPresented: $adding) {
                AddProjectForm(connection: connection) { id in
                    registeredId = id
                    adding = false
                    query = ""
                    store.send(.load)
                } checkList: { name in
                    adding = false
                    query = name
                    store.send(.load)
                }
            }
            .onChange(of: store.state.isLoading) { _, loading in
                guard !loading, let id = registeredId else { return }
                registeredId = nil
                if let added = store.state.projects.first(where: { $0.id == id }) { select(added) }
                else { failure = "등록한 프로젝트가 아직 목록에 없습니다. 목록을 다시 불러오세요." }
            }
            .onChange(of: connection.state.activeProfile?.id) { _, _ in dismiss() }
        }
        .presentationDetents([.fraction(0.8), .large])
    }

    @ViewBuilder private func section(_ title: String, _ projects: [ProjectSummary], _ palette: AgentFlowPalette) -> some View {
        if !projects.isEmpty {
            SectionHeading(text: title)
            ForEach(projects) { project in row(project, palette: palette) }
        }
    }

    private func row(_ project: ProjectSummary?, palette: AgentFlowPalette) -> some View {
        let current = selected == project?.id
        return Button { select(project) } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: project == nil ? "house" : project?.pinned == true ? "pin" : "folder").accessibilityHidden(true)
                VStack(alignment: .leading) {
                    Text(project?.name ?? (home ? "홈 전체" : "모든 프로젝트"))
                        .font(.body.weight(.semibold)).fixedSize(horizontal: false, vertical: true)
                    if let project, !project.path.isEmpty {
                        Text(project.path).font(.caption).foregroundStyle(palette.fg3).lineLimit(1).truncationMode(.middle)
                    }
                }
                Spacer(minLength: 0)
                if current { Image(systemName: "checkmark").accessibilityHidden(true) }
            }
            .multilineTextAlignment(.leading)
            .padding(.horizontal, AgentFlowSpace.u3).padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: 48, alignment: .leading)
            .background(current ? palette.ember.opacity(0.16) : Color.clear, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(current ? .isSelected : [])
        .accessibilityIdentifier("project-choice-\(project?.id ?? "all")")
        .id(project?.id ?? "")
    }

    private func select(_ project: ProjectSummary?) {
        guard connection.state.activeProfile != nil, registeredId == nil, allowsAll || project != nil else { return }
        if let project, !store.state.projects.contains(where: { $0.id == project.id }) { return }
        choose(project)
        dismiss()
    }
}

private struct AddProjectForm: View {
    @Environment(\.dismiss) private var dismiss
    let connection: ConnectionStore
    let added: (String) -> Void
    let checkList: (String) -> Void
    @State private var method = AddProjectMethod.folder
    @State private var blank = EmptyProjectCreation()
    @State private var path = ""
    @State private var busy = false
    @State private var failure: String?

    var body: some View {
        NavigationStack {
            Form {
                AddProjectMethodSection(
                    method: $method, busy: busy || blank.busy, blockedReason: connection.state.addProjectBlockedReason
                )
                if method == .blank {
                    EmptyProjectSection(creation: blank, submit: createBlank, checkList: checkList)
                } else {
                    Section("연결된 Desk의 저장소 경로") {
                        TextField("저장소 절대 경로", text: $path, axis: .vertical)
                            .autocorrectionDisabled()
                            #if os(iOS)
                            .textInputAutocapitalization(.never)
                            #endif
                        Text("폴더 이름을 프로젝트 이름으로 사용합니다. 필요하면 저장소에 실행 도구를 설치합니다.").font(.footnote)
                    }
                    if let failure { RefusalNoticeBanner(title: "등록을 확인하지 못했습니다", detail: failure) }
                }
            }
            .navigationTitle("프로젝트 추가")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소") { dismiss() }.disabled(busy || blank.busy) }
                ToolbarItem(placement: .confirmationAction) {
                    if method == .blank {
                        EmptyProjectSubmit(creation: blank, allowed: connection.state.canEditWorkspace, submit: createBlank)
                    } else {
                        Button("추가", action: register).disabled(busy || !connection.state.canEditWorkspace || !path.trimmingCharacters(in: .whitespacesAndNewlines).hasPrefix("/"))
                    }
                }
            }
            .interactiveDismissDisabled(busy || blank.busy)
        }
    }

    private func createBlank() {
        blank.create(connection) { added($0) }
    }

    private func register() {
        guard !busy, let workspace = connection.state.workspace, connection.state.canEditWorkspace else { return }
        let value = path.trimmingCharacters(in: .whitespacesAndNewlines)
        let request = WorkspaceRequest(connection.state)
        busy = true
        Task {
            defer { busy = false }
            do {
                let id = try await workspace.register(path: value)
                if request.accepts(connection) { added(id) }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                failure = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태와 프로젝트 목록을 확인하세요."
            }
        }
    }
}
