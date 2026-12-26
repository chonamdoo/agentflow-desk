import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import Foundation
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

    static func matchingEmptyProject(
        _ projects: [ProjectSummary],
        name: String,
        parentDir: String?
    ) -> ProjectSummary? {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else { return nil }
        func normalize(_ raw: String) -> String {
            var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            while value.count > 1, value.hasSuffix("/") {
                value.removeLast()
            }
            return value
        }
        let trimmedParent = parentDir?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let trimmedParent, !trimmedParent.isEmpty {
            let base = normalize(trimmedParent)
            let expected = base == "/" ? "/\(trimmedName)" : "\(base)/\(trimmedName)"
            return projects.first { normalize($0.path) == expected }
        }
        return projects.first { project in
            let url = URL(fileURLWithPath: normalize(project.path))
            return url.lastPathComponent == trimmedName
                && url.deletingLastPathComponent().lastPathComponent == "AgentFlow"
        }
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
                    else if connection.state.canEditWorkspace {
                        Button { adding = true } label: { Label("프로젝트 추가", systemImage: "plus") }
                    }
                }
            }
            .sheet(isPresented: $adding) {
                AddProjectForm(
                    store: store,
                    connection: connection,
                    onRefresh: { store.send(.load) },
                    onOpen: { id in openProject(id) }
                )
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

    private func openProject(_ id: String) {
        adding = false
        query = ""
        if let added = store.state.projects.first(where: { $0.id == id }) {
            registeredId = nil
            select(added)
        } else {
            registeredId = id
            if !store.state.isLoading {
                store.send(.load)
            }
        }
    }

    private func select(_ project: ProjectSummary?) {
        guard connection.state.activeProfile != nil, registeredId == nil, allowsAll || project != nil else { return }
        if let project, !store.state.projects.contains(where: { $0.id == project.id }) { return }
        choose(project)
        dismiss()
    }
}

struct AddProjectForm: View {
    private enum PendingAction: Equatable {
        case empty
        case localFolder
    }

    private struct ExistingProjectCheck {
        let request: WorkspaceRequest
        let name: String
        let parentDir: String?
    }

    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    let store: ProjectsStore
    let connection: ConnectionStore
    let onRefresh: () -> Void
    let onOpen: (String) -> Void

    init(
        store: ProjectsStore,
        connection: ConnectionStore,
        onRefresh: @escaping () -> Void,
        onOpen: @escaping (String) -> Void,
        initialName: String = ""
    ) {
        self.store = store
        self.connection = connection
        self.onRefresh = onRefresh
        self.onOpen = onOpen
        _name = State(initialValue: initialName)
    }

    @State private var name = ""
    @State private var parentDir = ""
    @State private var showingParentDir = false
    @State private var path = ""
    @State private var activeAction: PendingAction?
    @State private var created: WorkspaceClient.CreatedEmptyProject?
    @State private var emptyFailure: String?
    @State private var localFailure: String?
    @State private var checkingExisting: ExistingProjectCheck?
    @State private var existingProject: ProjectSummary?

    private var busy: Bool { activeAction != nil }
    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedParentDir: String? {
        let value = parentDir.trimmingCharacters(in: .whitespacesAndNewlines)
        return value.isEmpty ? nil : value
    }
    private var trimmedPath: String { path.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var cannotEditReason: String {
        if connection.state.activeProfile == nil {
            return "연결된 Desk가 없어요. 기기를 먼저 연결해 주세요."
        }
        if connection.state.activeProfile?.scope != .standard {
            return "보기 전용으로 연결된 기기에서는 프로젝트를 추가할 수 없어요."
        }
        if connection.state.requiresRepair {
            return "연결 인증을 다시 확인한 뒤 시도해 주세요."
        }
        return "Desk와 연결이 끊어졌어요. 연결되면 다시 시도해 주세요."
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        NavigationStack {
            Form {
                if !connection.state.canEditWorkspace {
                    Section {
                        InlineNotice(
                            tone: .needs,
                            icon: "exclamationmark.triangle",
                            title: "지금은 프로젝트를 추가할 수 없어요",
                            detail: cannotEditReason
                        )
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                        .listRowSeparator(.hidden)
                    }
                }
                Section("빈 프로젝트") {
                    TextField("예: 우리 동네 지도", text: $name)
                        .autocorrectionDisabled()
                        #if os(iOS)
                        .textInputAutocapitalization(.never)
                        #endif
                        .submitLabel(.done)
                        .disabled(busy || created != nil)
                        .accessibilityLabel("이름")
                        .accessibilityIdentifier("empty-project-name-input")
                    DisclosureGroup("저장 위치 직접 정하기", isExpanded: $showingParentDir) {
                        TextField("절대 경로 (비우면 기본 폴더)", text: $parentDir, axis: .vertical)
                            .urlInputTraits()
                            .disabled(busy || created != nil)
                            .accessibilityLabel("저장 위치")
                            .accessibilityIdentifier("empty-project-parent-input")
                        Text("비우면 Desk의 홈 폴더 아래 AgentFlow 폴더에 만들어요.")
                            .font(.footnote)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if created == nil {
                        Button(action: createEmptyProject) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                if activeAction == .empty {
                                    ProgressView().controlSize(.small)
                                }
                                Text("빈 프로젝트 만들기")
                            }
                            .frame(maxWidth: .infinity)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(busy || !connection.state.canEditWorkspace || trimmedName.isEmpty)
                        .accessibilityIdentifier("empty-project-create-button")
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                        .listRowSeparator(.hidden)
                    } else if let created {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            InlineNotice(
                                tone: .done,
                                icon: "checkmark.circle",
                                title: "빈 프로젝트를 만들었어요",
                                detail: created.path
                            )
                            .accessibilityElement(children: .contain)
                            .accessibilityIdentifier("empty-project-created-notice")
                            Button("프로젝트 열기") {
                                onOpen(created.id)
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .accessibilityIdentifier("empty-project-open-button")
                        }
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                        .listRowSeparator(.hidden)
                    }
                    if checkingExisting != nil {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ProgressView().controlSize(.small)
                            Text("목록에 이미 생겼는지 확인하는 중이에요.")
                                .font(.footnote)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    if let existingProject {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            InlineNotice(
                                tone: .needs,
                                icon: "folder",
                                title: "이미 목록에 있는 프로젝트예요",
                                detail: existingProject.path
                            )
                            .accessibilityElement(children: .contain)
                            .accessibilityIdentifier("empty-project-existing-notice")
                            Button("기존 프로젝트 열기") {
                                onOpen(existingProject.id)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("empty-project-open-existing-button")
                        }
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                        .listRowSeparator(.hidden)
                    }
                    if let emptyFailure {
                        RefusalNoticeBanner(title: "빈 프로젝트를 만들지 못했어요", detail: emptyFailure)
                            .accessibilityElement(children: .contain)
                            .accessibilityIdentifier("empty-project-error-banner")
                            .listRowBackground(Color.clear)
                            .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                            .listRowSeparator(.hidden)
                    }
                }
                Section("가진 것에서 시작") {
                    Text("이 컴퓨터의 폴더")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    TextField("저장소 절대 경로", text: $path, axis: .vertical)
                        .urlInputTraits()
                        .disabled(busy || created != nil)
                        .accessibilityLabel("컴퓨터의 폴더 경로")
                        .accessibilityIdentifier("local-project-path-input")
                    Text("폴더는 컴퓨터에 있어요. 휴대폰에서는 경로를 적어 주세요. 폴더 이름을 프로젝트 이름으로 사용하고, 필요하면 저장소에 실행 도구를 설치해요.")
                        .font(.footnote)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    Button(action: register) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            if activeAction == .localFolder {
                                ProgressView().controlSize(.small)
                            }
                            Text("이 폴더 추가")
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(busy || created != nil || !connection.state.canEditWorkspace || !trimmedPath.hasPrefix("/"))
                    .accessibilityIdentifier("local-project-add-button")
                    .listRowBackground(Color.clear)
                    .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                    .listRowSeparator(.hidden)
                    if let localFailure {
                        RefusalNoticeBanner(title: "등록을 확인하지 못했습니다", detail: localFailure)
                            .listRowBackground(Color.clear)
                            .listRowInsets(EdgeInsets(top: AgentFlowSpace.u1, leading: 0, bottom: AgentFlowSpace.u1, trailing: 0))
                            .listRowSeparator(.hidden)
                    }
                }
            }
            .navigationTitle("프로젝트 추가")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button(created == nil ? "취소" : "닫기") { dismiss() }.disabled(busy)
                }
            }
            .interactiveDismissDisabled(busy)
            .onChange(of: name) { _, _ in
                checkingExisting = nil
                existingProject = nil
            }
            .onChange(of: parentDir) { _, _ in
                checkingExisting = nil
                existingProject = nil
            }
            .onChange(of: store.state.isLoading) { _, loading in
                guard !loading, created == nil, let check = checkingExisting else { return }
                checkingExisting = nil
                guard check.request.accepts(connection) else { return }
                if store.state.errorMessage != nil {
                    emptyFailure = "같은 이름의 폴더가 이미 있어요. 목록을 다시 불러오지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요."
                } else if let matched = ProjectDirectory.matchingEmptyProject(
                    store.state.projects,
                    name: check.name,
                    parentDir: check.parentDir
                ) {
                    existingProject = matched
                    emptyFailure = nil
                } else {
                    emptyFailure = "같은 이름의 폴더가 이미 있어요. 목록을 다시 불러왔지만 등록된 프로젝트는 찾지 못했어요. 다른 이름을 써 주세요."
                }
            }
            .onChange(of: DirectoryScope(connection.state)) { _, _ in
                checkingExisting = nil
                created = nil
                existingProject = nil
                emptyFailure = nil
                localFailure = nil
            }
        }
    }

    private func createEmptyProject() {
        guard !busy, created == nil, let workspace = connection.state.workspace, connection.state.canEditWorkspace else { return }
        let submittedName = trimmedName
        guard !submittedName.isEmpty else { return }
        let submittedParent = trimmedParentDir
        let request = WorkspaceRequest(connection.state)
        activeAction = .empty
        emptyFailure = nil
        existingProject = nil
        checkingExisting = nil
        Task {
            defer { activeAction = nil }
            do {
                let result = try await workspace.createEmpty(name: submittedName, parentDir: submittedParent)
                guard request.accepts(connection) else { return }
                created = result
                onRefresh()
            } catch {
                guard request.accepts(connection, error: error) else { return }
                emptyFailure = WorkspaceClient.emptyProjectErrorMessage(for: error)
                if WorkspaceClient.isProjectFolderExists(error) {
                    checkingExisting = ExistingProjectCheck(
                        request: request,
                        name: submittedName,
                        parentDir: submittedParent
                    )
                    existingProject = nil
                    onRefresh()
                }
            }
        }
    }

    private func register() {
        guard !busy, created == nil, let workspace = connection.state.workspace, connection.state.canEditWorkspace else { return }
        let value = trimmedPath
        let request = WorkspaceRequest(connection.state)
        activeAction = .localFolder
        localFailure = nil
        Task {
            defer { activeAction = nil }
            do {
                let id = try await workspace.register(path: value)
                if request.accepts(connection) { onOpen(id) }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                localFailure = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태와 프로젝트 목록을 확인하세요."
            }
        }
    }
}
