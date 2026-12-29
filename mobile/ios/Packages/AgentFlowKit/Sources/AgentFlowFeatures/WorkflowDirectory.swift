import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct PlanningDraft: Equatable {
    var name = ""
    var steps = [String]()

    init() {}

    init?(name: String, text: String) {
        self.name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        steps = text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
        guard !self.name.isEmpty, !steps.isEmpty else { return nil }
    }

    mutating func move(_ index: Int, by delta: Int) {
        guard steps.indices.contains(index), delta == -1 || delta == 1, steps.indices.contains(index + delta) else { return }
        steps.swapAt(index, index + delta)
    }

    var outline: String {
        func quote(_ value: String) -> String {
            let encoder = JSONEncoder()
            encoder.outputFormatting = .withoutEscapingSlashes
            guard let data = try? encoder.encode(value) else { return "\"\"" }
            return String(decoding: data, as: UTF8.self)
        }
        return (["name: " + quote(name), "steps:"] + steps.map { "  - " + quote($0) }).joined(separator: "\n")
    }
}

enum WorkflowAction {
    case conversation(String)
    case schedules

    func route(in bots: [BotSummary]) -> AppRoute? {
        switch self {
        case .conversation(let id):
            guard let bot = bots.first(where: { $0.id == id }) else { return nil }
            return .botThread(botId: id, botName: bot.displayName, runId: bot.activeRunId)
        case .schedules:
            return .schedules
        }
    }
}

func workflowRunProgressLabel(_ run: WorkflowRunSummary) -> String {
    switch run.status {
    case .cancelled, .pending:
        return run.status.labelKo
    case .failed:
        return run.delegation != nil ? "코딩 위임 실패" : run.status.labelKo
    case .needsYou:
        return "확인 필요"
    case .waitingHandoff:
        return "승인 대기"
    case .running:
        guard let delegation = run.delegation, delegation.stepIndex == run.currentStepIndex else {
            return run.status.labelKo
        }
        if delegation.verificationPending {
            return "코딩 완료 검증 대기"
        }
        switch delegation.delegationStatus.uppercased() {
        case "PENDING":
            return "코딩 위임 제출 준비"
        case "SUBMITTED", "RUNNING":
            return "코딩 실행 중"
        case "NEEDS_YOU":
            return "확인 필요"
        case "FAILED":
            return "코딩 위임 실패"
        case "CANCELLED":
            return "취소됨"
        default:
            return run.status.labelKo
        }
    case .succeeded:
        guard let verified = run.verifiedStepIndexes else {
            return run.status.labelKo
        }
        return verified.isEmpty ? "기록상 완료 · 코딩 검증 미확인" : "코딩 검증 완료"
    }
}

struct WorkflowDirectory: View {
    let connection: ConnectionStore
    let bots: [BotSummary]
    var projects: [ProjectSummary] = []
    let router: AppRouter
    let channels: () -> Void
    @State private var page: Page?
    @State private var draft = PlanningDraft()
    @State private var openChannels = false
    @State private var pending: WorkflowAction?

    private enum Page: String, Identifiable {
        case plan = "작업 흐름"
        case agent = "에이전트 구성"
        var id: Self { self }
    }

    var body: some View {
        SectionHeading(text: "프로젝트 지침, 자동화와 작업 단계")
        DirectoryLink(title: "코딩 작업 흐름", detail: "단계 초안과 봇별 실행 기록", button: "단계 보기") { page = .plan }
        Divider()
        DirectoryLink(title: "에이전트 구성", detail: "프로젝트 지침, MCP 서버, 훅과 스킬", button: "구성 보기") { page = .agent }
        Divider()
        DirectoryLink(title: "연결 · 채널", detail: "외부 수신과 허용 범위", button: "연결 관리", action: channels)
        Divider()
        DirectoryLink(title: "예약 작업", detail: "봇별 일정과 자동화", button: "자동화 관리") {
            router.pendingScheduleRoutineId = nil
            router.push(.schedules)
        }
            .sheet(item: $page, onDismiss: {
                if openChannels { openChannels = false; channels() }
                if let action = pending {
                    pending = nil
                    if let route = action.route(in: bots) { router.push(route) }
                }
            }) { destination in
                NavigationStack {
                    Group {
                        switch destination {
                        case .plan:
                            PlanBrowser(connection: connection, bots: bots, projects: projects, draft: $draft) { action in
                                pending = action
                                page = nil
                            }
                        case .agent:
                            AgentSettingsDirectory {
                                openChannels = true
                                page = nil
                            }
                        }
                    }
                    .navigationTitle(destination.rawValue)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("닫기") { page = nil } }
                    }
                }
            }
    }
}

private struct AgentSettingsDirectory: View {
    let channels: () -> Void
    @State private var tab = Panel.instructions

    private enum Panel: String, CaseIterable {
        case instructions = "AGENTS.md"
        case guidance = "CLAUDE.md"
        case tools = "MCP 서버"
        case applied = "적용된 설정"
        case hooks = "훅"
        case skills = "스킬"
        case memories = "메모리"
        case delegates = "서브 에이전트"

        var guidanceText: String {
            switch self {
            case .instructions, .guidance: "프로젝트별 작업 지침과 적용 범위를 확인하세요."
            case .tools: "설치 상태와 봇별 권한은 연결 · 채널에서 확인할 수 있습니다."
            case .applied: "새 대화가 불러온 설정과 프로젝트 기본값을 비교하세요."
            case .hooks: "자동으로 실행할 명령과 실행 조건을 검토하세요."
            case .skills: "프로젝트에서 사용할 스킬과 설명을 관리하세요."
            case .memories: "에이전트가 저장하는 메모리와 적용 범위를 확인하세요."
            case .delegates: "위임할 작업과 도구 권한을 검토하세요."
            }
        }
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    ForEach(Panel.allCases, id: \.self) { panel in
                        FilterChip(title: panel.rawValue, count: nil, isSelected: panel == tab) { tab = panel }
                    }
                }
                SectionHeading(text: tab.rawValue)
                Text(tab.guidanceText)
                if tab == .tools {
                    DirectoryLink(title: "도구 찾기", detail: "서버 목록과 직접 추가 안내", action: channels)
                }
                Text("데스크톱의 에이전트 구성에서 확인하고 변경하세요. 이 기기에서는 설정 파일을 읽거나 수정할 수 없습니다.")
                    .font(.footnote).foregroundStyle(.secondary)
            }.padding(AgentFlowSpace.u4)
        }
    }
}

private struct PlanBrowser: View {
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    let connection: ConnectionStore
    let bots: [BotSummary]
    let projects: [ProjectSummary]
    @Binding var draft: PlanningDraft
    let open: (WorkflowAction) -> Void
    @State private var tab = Panel.coding
    @State private var editing = false
    @State private var botID = ""
    @State private var workflows = [WorkspaceClient.WorkflowList.Workflow]()
    @State private var runs = [WorkflowRunSummary]()
    @State private var error: String?
    @State private var revision = 0
    @State private var loaded: Load?
    @State private var loadGeneration: UInt64 = 0

    private enum Panel: String, CaseIterable {
        case coding = "코딩 작업 흐름"
        case bots = "봇 작업 흐름"
        case history = "실행 기록"
    }

    private struct Load: Equatable {
        let bot: String?
        let tab: Panel
        let revision: Int
    }

    var body: some View {
        let selection = botID.isEmpty ? bots.first?.id : bots.first(where: { $0.id == botID })?.id
        let request = Load(bot: selection, tab: tab, revision: revision)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    ForEach(Panel.allCases, id: \.self) { panel in
                        FilterChip(title: panel.rawValue, count: nil, isSelected: panel == tab) { tab = panel }
                    }
                }
                if tab == .coding {
                    coding
                } else if bots.isEmpty {
                    Text("봇 목록이 비어 있습니다. 연결 상태와 등록된 봇을 확인하세요.")
                } else {
                    Picker("봇 선택", selection: Binding(get: { selection ?? "" }, set: { botID = $0 })) {
                        if selection == nil { Text("선택하세요").tag("") }
                        ForEach(bots) { bot in Text(bot.displayName).tag(bot.id) }
                    }.pickerStyle(.menu)
                    if let selection {
                        if tab == .bots {
                            ViewThatFits(in: .horizontal) {
                                HStack { actions(for: selection) }
                                VStack(alignment: .leading) { actions(for: selection) }
                            }
                        }
                        if loaded != request {
                            ProgressView()
                        } else if let error {
                            EmptyStateCard(title: "작업 흐름을 확인할 수 없습니다", detail: error, actionTitle: "다시 불러오기") { revision += 1 }
                        } else if tab == .bots {
                            if workflows.isEmpty { Text("이 봇에 등록된 작업 흐름이 없습니다.") }
                            ForEach(workflows) { flow in
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                                    Text(flow.name).font(.headline)
                                    Text("\(flow.enabled ? "사용 중" : "사용 안 함") · 스킬 \(flow.skillIds.count)개")
                                    ForEach(flow.definition.steps.indices, id: \.self) { index in
                                        Text("\(index + 1). \(flow.definition.steps[index].stepName)")
                                    }
                                }.frame(maxWidth: .infinity, alignment: .leading).padding(AgentFlowSpace.u4).agentFlowCard()
                            }
                        } else {
                            if runs.isEmpty { Text("아직 실행 기록이 없습니다.") }
                            ForEach(runs) { run in
                                KeyValueCard(rows: [("작업 흐름", run.workflowId), ("상태", workflowRunProgressLabel(run)), ("단계", "\(run.completedSteps) / \(run.stepCount)")])
                            }
                        }
                    }
                }
            }.padding(AgentFlowSpace.u4)
        }
        .sheet(isPresented: $editing) { PlanEditor(draft: $draft) }
        .task(id: request) { await load(request) }
        .onChange(of: realtimeSignals.workflowToken(for: selection)) { _, _ in
            guard selection != nil, tab != .coding else { return }
            Task { await load(request, preserveContent: true) }
        }
    }

    @ViewBuilder private func actions(for bot: String) -> some View {
        Button("대화 열기") { open(.conversation(bot)) }
            .buttonStyle(SurfaceSecondaryButtonStyle())
        Button("자동화 관리") { open(.schedules) }
            .buttonStyle(SurfaceSecondaryButtonStyle())
    }

    private func load(_ request: Load, preserveContent: Bool = false) async {
        guard !Task.isCancelled else { return }
        loadGeneration &+= 1
        let generation = loadGeneration
        if !preserveContent {
            loaded = nil
            error = nil
        }
        guard let bot = request.bot, request.tab != .coding else { return }
        let session = WorkspaceRequest(connection.state)
        do {
            guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
            if request.tab == .bots {
                let result = try await client.workflowList(for: bot)
                let currentBot = botID.isEmpty ? bots.first?.id : bots.first(where: { $0.id == botID })?.id
                guard !Task.isCancelled, loadGeneration == generation, session.accepts(connection), currentBot == bot, tab == request.tab else { return }
                workflows = result.workflows
            } else {
                let result = try await client.runHistory(for: bot)
                let currentBot = botID.isEmpty ? bots.first?.id : bots.first(where: { $0.id == botID })?.id
                guard !Task.isCancelled, loadGeneration == generation, session.accepts(connection), currentBot == bot, tab == request.tab else { return }
                runs = result.filter { $0.botId == bot }
            }
            error = nil
            loaded = request
        } catch {
            let currentBot = botID.isEmpty ? bots.first?.id : bots.first(where: { $0.id == botID })?.id
            guard !Task.isCancelled, loadGeneration == generation, session.accepts(connection, error: error), currentBot == bot, tab == request.tab else { return }
            self.error = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태와 권한을 확인하세요."
            loaded = request
        }
    }

    @ViewBuilder private var coding: some View {
        WorkflowCompositionSection(connection: connection, projects: projects)
        Divider()
        Text("단계와 실행 순서를 정리하세요. 초안은 이 설정 화면을 벗어나면 사라지며 실행 중인 작업에 영향을 주지 않습니다.")
            .font(.footnote).foregroundStyle(.secondary)
        Button("작업 흐름 편집") { editing = true }.buttonStyle(SurfaceSecondaryButtonStyle())
        if !draft.steps.isEmpty {
            Text(draft.name).font(.headline)
            ForEach(draft.steps.indices, id: \.self) { i in
                HStack {
                    Text("\(i + 1). \(draft.steps[i])").fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    move(i, -1)
                    move(i, 1)
                }.padding(.horizontal, AgentFlowSpace.u4).padding(.vertical, AgentFlowSpace.u2).agentFlowCard()
            }
            DisclosureGroup("YAML 보기") { Text(verbatim: draft.outline).font(.body.monospaced()).textSelection(.enabled) }
        }
    }

    private func move(_ i: Int, _ direction: Int) -> some View {
        Button { draft.move(i, by: direction) } label: {
            Image(systemName: direction < 0 ? "arrow.up" : "arrow.down")
                .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                .contentShape(Rectangle())
        }
        .disabled(!draft.steps.indices.contains(i + direction))
        .accessibilityLabel("\(i + 1)단계 \(direction < 0 ? "위로" : "아래로")")
    }
}

private struct PlanEditor: View {
    @Binding var draft: PlanningDraft
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var text = ""
    @State private var prepared = false

    var body: some View {
        let proposed = PlanningDraft(name: name, text: text)
        NavigationStack {
            Form {
                TextField("작업 흐름 이름", text: $name)
                Section("단계마다 한 줄씩 입력하세요.") { TextEditor(text: $text).accessibilityLabel("작업 단계").frame(minHeight: AgentFlowComponentSize.composerMinHeight) }
                Text("설정 화면에서만 사용하는 초안입니다.")
            }
            .navigationTitle("작업 흐름 편집")
            .safeAreaInset(edge: .bottom, spacing: 0) {
                HStack {
                    Spacer(minLength: 0)
                    Button("취소") { dismiss() }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    Button("초안 적용") { if let proposed { draft = proposed; dismiss() } }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .disabled(proposed == nil)
                }
                .padding(AgentFlowSpace.u3)
                .background(.bar)
            }
        }.onAppear {
            guard !prepared else { return }
            name = draft.name
            text = draft.steps.joined(separator: "\n")
            prepared = true
        }
    }
}
