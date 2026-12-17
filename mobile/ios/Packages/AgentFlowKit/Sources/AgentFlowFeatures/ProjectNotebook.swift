import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ProjectNotebook: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    @State private var draft = ""
    @State private var editing = false
    @State private var inspecting = false

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            DirectoryLink(title: "생각 정리", detail: draft.isEmpty ? "아이디어와 다음 할 일" : draft, button: "메모 열기") {
                editing = true
            }
            Divider()
            DirectoryLink(title: "Diff · PR", detail: "Git 상태와 터미널 기록", button: "Git · 터미널") {
                inspecting = true
            }
        }
        .sheet(isPresented: $editing) { NoteEditor(note: $draft, project: project.name) }
        .sheet(isPresented: $inspecting) {
            SessionInspection(project: project, connection: connection)
        }
    }
}

private struct NoteEditor: View {
    @Binding var note: String
    let project: String
    @State private var text = ""
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Section("다음에 살펴볼 내용") {
                    TextEditor(text: $text).frame(minHeight: AgentFlowComponentSize.composerMinHeight)
                        .accessibilityLabel("다음에 살펴볼 내용")
                }
                Text("\(project) 개요를 벗어나면 메모가 사라집니다. 서버로 전송하지 않습니다.")
            }
            .navigationTitle("생각 정리")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("저장") { note = text; dismiss() }.disabled(note == text)
                }
            }
        }
        .onAppear { text = note }
    }
}

private struct SessionInspection: View {
    let project: ProjectSummary
    let connection: ConnectionStore
    @Environment(\.dismiss) private var dismiss
    @State private var selectedID = ""
    @State private var loaded: Request?
    @State private var git: WorkspaceClient.BranchStatus?
    @State private var actions: Int?
    @State private var revision = 0

    private struct Request: Equatable {
        let session: ProjectSessionSummary?
        let revision: Int
    }

    var body: some View {
        let sessions = project.sessions.filter { $0.projectId == project.id && !$0.isArchived }
        let selected = sessions.first { $0.id == selectedID } ?? sessions.first
        let request = Request(session: selected, revision: revision)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    Text(project.name).font(.headline)
                    SectionHeading(text: "Git · 터미널")
                    KeyValueCard(rows: [("저장소", project.githubRepository ?? "연결 정보 없음"), ("기본 브랜치", project.defaultBranch ?? "정보 없음")])
                    if !sessions.isEmpty {
                        Picker("대화", selection: Binding(get: { selected?.id ?? "" }, set: { selectedID = $0 })) {
                            ForEach(sessions) { Text($0.title).tag($0.id) }
                        }.pickerStyle(.menu)
                    }
                    if selected == nil {
                        Text("Git 상태와 터미널 기록을 확인하려면 이 프로젝트에 보관되지 않은 대화가 필요합니다.")
                    } else if loaded != request {
                        ProgressView()
                    } else {
                        SectionHeading(text: "Git 상태")
                        if let git {
                            KeyValueCard(rows: [
                                ("브랜치", git.branch ?? "정보 없음"),
                                ("변경", git.clean ? "없음" : git.truncated ? "일부만 확인됨" : "있음"),
                                ("앞섬 · 뒤처짐", "\(git.ahead) · \(git.behind)")
                            ])
                        } else { Text("저장소 상태나 조회 권한을 확인하세요.") }
                        SectionHeading(text: "터미널 기록")
                        Text(actions.map { "대화에 기록된 명령 항목 \($0)개" } ?? "기록을 불러올 수 없습니다.")
                        Button("다시 불러오기") { revision += 1 }.buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                    Text("이 화면에서는 명령을 입력하거나 실행할 수 없습니다.").font(.footnote).foregroundStyle(.secondary)
                }.padding(AgentFlowSpace.u4)
            }
            .navigationTitle("Diff · PR")
            .toolbar { ToolbarItem(placement: .cancellationAction) { Button("닫기") { dismiss() } } }
            .task(id: request) { await load(request) }
        }
    }

    private func load(_ request: Request) async {
        guard !Task.isCancelled else { return }
        loaded = nil
        git = nil
        actions = nil
        guard let session = request.session else { return }
        let scope = WorkspaceRequest(connection.state)
        var branch: WorkspaceClient.BranchStatus?
        var count: Int?
        if let client = connection.state.workspace {
            do {
                branch = try await client.branchStatus(session.id)
            } catch {
                guard !Task.isCancelled, scope.accepts(connection, error: error) else { return }
                if case DomainError.unauthorized = error {
                    loaded = request
                    return
                }
            }
            guard !Task.isCancelled, scope.accepts(connection) else { return }
            do {
                count = try await client.commandCount(session)
            } catch {
                guard !Task.isCancelled, scope.accepts(connection, error: error) else { return }
                if case DomainError.unauthorized = error {
                    loaded = request
                    return
                }
            }
        }
        guard !Task.isCancelled, scope.accepts(connection) else { return }
        git = branch
        actions = count
        loaded = request
    }
}
