import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct WorkflowCompositionSection: View {
    private static let starterCustomYaml = """
    version: 2
    kind: graph
    entry: work
    nodes:
      work:
        kind: agent_step
        phase: executing
        workspace: integration
      done:
        kind: done
        disposition: pr
    routes:
      work:
        exited: done
    """

    let connection: ConnectionStore
    let projects: [ProjectSummary]
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    @State private var selectedProjectId = ""
    @State private var startTitle = ""
    @State private var startTask = ""
    @State private var requestIdTracker = AfStartRequestIdTracker()
    @State private var list: AfCompositionList?
    @State private var isLoading = false
    @State private var loadError: String?
    @State private var actionNotice: String?
    @State private var actionIsFailure = false
    @State private var startingId: String?
    @State private var editingItem: AfCompositionItem?
    @State private var isCreatingCustom = false
    @State private var openedSheetId: String?
    @State private var revision = 0

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let activeProjectId = resolvedProjectId
        let scope = connection.state.activeProfile?.scope
        let isReadOnly = scope == .readonly
        let canWrite = connection.state.canEditWorkspace && scope == .standard
        let trimmedTitle = startTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTask = startTask.trimmingCharacters(in: .whitespacesAndNewlines)
        let hasStartInput = !trimmedTitle.isEmpty && !trimmedTask.isEmpty
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "팀 작업 흐름 실행 · 관리")
            if projects.isEmpty {
                NaraNote(message: "등록된 프로젝트가 없습니다.", tone: .neutral)
            } else {
                NaraFormRow(label: "프로젝트") {
                    Picker("프로젝트", selection: Binding(get: { activeProjectId ?? "" }, set: { selectedProjectId = $0 })) {
                        ForEach(projects) { project in
                            Text(project.name).tag(project.id)
                        }
                    }
                    .pickerStyle(.menu)
                    .accessibilityIdentifier("workflow-composition-project-picker")
                }

                if isReadOnly {
                    NaraNote(
                        message: "보기 전용 연결에서는 작업 흐름을 시작하거나 수정할 수 없습니다.",
                        tone: .neutral
                    )
                    .accessibilityIdentifier("workflow-composition-readonly-note")
                } else if !canWrite {
                    NaraNote(
                        message: "연결 상태를 확인하세요.",
                        reason: "호스트 연결이 정상이고 쓰기 권한이 있을 때만 작업 흐름을 시작하거나 수정할 수 있습니다.",
                        tone: .offline
                    )
                    .accessibilityIdentifier("workflow-composition-offline-note")
                } else {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        TextField("작업 제목 (필수)", text: $startTitle)
                            .textFieldStyle(.roundedBorder)
                            .accessibilityIdentifier("workflow-start-title")
                        TextField("작업 내용 (필수)", text: $startTask, axis: .vertical)
                            .textFieldStyle(.roundedBorder)
                            .lineLimit(2...4)
                            .accessibilityIdentifier("workflow-start-task")
                    }
                }

                if let actionNotice {
                    NaraNote(
                        message: actionIsFailure ? "작업 흐름 실패" : "작업 흐름",
                        reason: actionNotice,
                        tone: actionIsFailure ? .failed : .neutral,
                        actionTitle: "닫기",
                        onAction: { self.actionNotice = nil }
                    )
                    .accessibilityIdentifier("workflow-composition-action-notice")
                }

                if isLoading {
                    ProgressView("팀 작업 흐름 불러오는 중")
                } else if let loadError {
                    EmptyStateCard(
                        title: "팀 작업 흐름을 불러오지 못했습니다",
                        detail: loadError,
                        actionTitle: "다시 불러오기"
                    ) { revision += 1 }
                } else if let list {
                    if let pin = list.pinnedComposition {
                        teamPinBanner(pin)
                    }

                    let defaultDecision = AfCompositionStartGate.evaluate(
                        pin: list.pinnedComposition,
                        item: nil,
                        managed: false,
                        scope: scope
                    )
                    if canWrite {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Button(startingId == "__default__" ? "시작 중…" : "기본 흐름으로 시작") {
                                startFlow(
                                    projectId: list.project,
                                    composition: nil,
                                    trackingId: "__default__",
                                    label: "기본 흐름"
                                )
                            }
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .disabled(!defaultDecision.isAllowed || !hasStartInput || startingId != nil)
                            .accessibilityIdentifier("workflow-start-default")

                            Button("새 커스텀 흐름") {
                                let sheetId = "workflow-composition-create"
                                if NaraSheetSlotHelper.acquire(id: sheetId, coordinator: sheetCoordinator) {
                                    openedSheetId = sheetId
                                    isCreatingCustom = true
                                }
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("workflow-custom-create")
                        }
                        if let blocked = defaultDecision.reasonKo {
                            Text(blocked)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.failed)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("workflow-default-blocked-reason")
                        }
                    }

                    ForEach(list.allItems) { item in
                        compositionRow(
                            item: item,
                            pin: list.pinnedComposition,
                            projectId: list.project,
                            canWrite: canWrite,
                            hasStartInput: hasStartInput,
                            scope: scope,
                            palette: palette
                        )
                    }
                }
            }
        }
        .task(id: "\(activeProjectId ?? "")-\(revision)") {
            await loadCompositions(projectId: activeProjectId)
        }
        .onDisappear {
            if let old = openedSheetId {
                NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                openedSheetId = nil
            }
        }
        .sheet(
            item: $editingItem,
            onDismiss: {
                if let old = openedSheetId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                    openedSheetId = nil
                }
            }
        ) { item in
            if let projectId = activeProjectId {
                WorkflowCompositionEditorSheet(
                    connection: connection,
                    projectId: projectId,
                    initialId: item.id,
                    initialYaml: item.yaml ?? "",
                    expectedSha256: item.sha256,
                    isNew: false
                ) {
                    revision += 1
                    actionIsFailure = false
                    actionNotice = "'\(item.id)' 흐름을 저장했습니다."
                }
            }
        }
        .sheet(
            isPresented: $isCreatingCustom,
            onDismiss: {
                if let old = openedSheetId {
                    NaraSheetSlotHelper.release(id: old, coordinator: sheetCoordinator)
                    openedSheetId = nil
                }
            }
        ) {
            if let projectId = activeProjectId {
                WorkflowCompositionEditorSheet(
                    connection: connection,
                    projectId: projectId,
                    initialId: "",
                    initialYaml: Self.starterCustomYaml,
                    expectedSha256: nil,
                    isNew: true
                ) {
                    revision += 1
                    actionIsFailure = false
                    actionNotice = "새 커스텀 흐름을 저장했습니다."
                }
            }
        }
    }

    private var resolvedProjectId: String? {
        if !selectedProjectId.isEmpty, projects.contains(where: { $0.id == selectedProjectId }) {
            return selectedProjectId
        }
        return projects.first?.id
    }

    @ViewBuilder
    private func teamPinBanner(_ pin: TeamCompositionPin) -> some View {
        let label = pin.label ?? pin.source
        let tone: NaraNoteTone = pin.isRoutable && !pin.isManagedOnly ? .neutral : .failed
        let detail = pin.reason
            ?? (pin.isManagedOnly
                ? "이 팀 고정 흐름은 Linux 관리형 실행이 필요해 모바일에서 시작할 수 없습니다."
                : "출처: \(pin.source)")
        NaraNote(
            message: "팀 고정 흐름: \(label)",
            reason: detail,
            tone: tone
        )
        .accessibilityIdentifier("workflow-team-pin-banner")
    }

    @ViewBuilder
    private func compositionRow(
        item: AfCompositionItem,
        pin: TeamCompositionPin?,
        projectId: String,
        canWrite: Bool,
        hasStartInput: Bool,
        scope: MobileScope?,
        palette: AgentFlowPalette
    ) -> some View {
        let decision = AfCompositionStartGate.evaluate(pin: pin, item: item, managed: false, scope: scope)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Text(item.displayTitle)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                if item.pinned {
                    Text("고정됨")
                        .font(AgentFlowFont.xxxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u1_5)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .background(Capsule().fill(palette.s2))
                        .accessibilityIdentifier("workflow-item-pinned-\(item.id)")
                }
                if !item.isSelectable || item.isBlockedByTeamPin {
                    Text("선택 불가")
                        .font(AgentFlowFont.xxxs.weight(.semibold))
                        .foregroundStyle(palette.failed)
                        .padding(.horizontal, AgentFlowSpace.u1_5)
                        .padding(.vertical, AgentFlowSpace.u0_5)
                        .background(Capsule().fill(palette.hov))
                        .accessibilityIdentifier("workflow-item-blocked-\(item.id)")
                }
                Spacer(minLength: 0)
            }
            Text(item.isBuiltin ? "내장 흐름 · \(item.id)" : "커스텀 흐름 · \(item.id)")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            if let summary = item.summary, !summary.isEmpty {
                Text(summary)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let reason = item.blockedReason ?? item.teamPinConflict?.message ?? decision.reasonKo, !decision.isAllowed {
                Text(reason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.failed)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if canWrite {
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(startingId == item.id ? "시작 중…" : "시작") {
                        startFlow(
                            projectId: projectId,
                            composition: item.effectiveSelector,
                            trackingId: item.id,
                            label: item.displayTitle
                        )
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                    .disabled(!decision.isAllowed || !hasStartInput || startingId != nil)
                    .accessibilityIdentifier("workflow-start-\(item.id)")

                    if !item.isBuiltin {
                        Button("편집") {
                            let sheetId = "workflow-composition-edit-\(item.id)"
                            if NaraSheetSlotHelper.acquire(id: sheetId, coordinator: sheetCoordinator) {
                                openedSheetId = sheetId
                                editingItem = item
                            }
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .accessibilityIdentifier("workflow-edit-\(item.id)")
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func loadCompositions(projectId: String?) async {
        guard let projectId, !projectId.isEmpty else {
            list = nil
            return
        }
        isLoading = true
        loadError = nil
        do {
            guard let client = connection.state.workspace?.workflowCompositionClient() else {
                throw DomainError.noActiveProfile
            }
            let result = try await client.list(projectId: projectId)
            guard !Task.isCancelled else { return }
            list = result
        } catch {
            guard !Task.isCancelled else { return }
            if case DomainError.unauthorized = error {
                connection.send(.sessionUnauthorized)
            }
            loadError = (error as? DomainError)?.userFacingMessageKo ?? "작업 흐름 목록을 불러오지 못했습니다."
        }
        isLoading = false
    }

    private func startFlow(projectId: String, composition: String?, trackingId: String, label: String) {
        let trimmedTitle = startTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedTask = startTask.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty, !trimmedTask.isEmpty else {
            actionIsFailure = true
            actionNotice = "작업 제목과 작업 내용을 모두 입력하세요."
            return
        }
        startingId = trackingId
        actionNotice = nil
        let key = AfStartRequestKey(
            projectId: projectId,
            composition: composition,
            title: trimmedTitle,
            task: trimmedTask
        )
        let requestId = requestIdTracker.requestId(for: key)
        Task {
            defer { startingId = nil }
            do {
                guard let client = connection.state.workspace?.workflowCompositionClient() else {
                    throw DomainError.noActiveProfile
                }
                let outcome = try await client.start(
                    projectId: projectId,
                    title: trimmedTitle,
                    task: trimmedTask,
                    composition: composition,
                    requestId: requestId,
                    managed: false
                )
                requestIdTracker.finishSuccess()
                startTitle = ""
                startTask = ""
                actionIsFailure = false
                if let runId = outcome.runId, !runId.isEmpty {
                    actionNotice = "'\(label)' 실행을 시작했습니다. (\(runId))"
                } else {
                    actionNotice = "'\(label)' 실행을 시작했습니다."
                }
                revision += 1
            } catch DomainError.serverRefused(let code, let message) {
                requestIdTracker.finishFailure(DomainError.serverRefused(code: code, message: message))
                actionIsFailure = true
                let trimmedMessage = message.trimmingCharacters(in: .whitespacesAndNewlines)
                actionNotice = trimmedMessage.isEmpty
                    ? AfCompositionStartGate.refusalMessageKo(code: code, fallback: "")
                    : trimmedMessage
            } catch {
                requestIdTracker.finishFailure(error)
                actionIsFailure = true
                actionNotice = (error as? DomainError)?.userFacingMessageKo ?? "작업 흐름을 시작하지 못했습니다."
            }
        }
    }
}

private struct WorkflowCompositionEditorSheet: View {
    let connection: ConnectionStore
    let projectId: String
    @State var flowId: String
    @State var yaml: String
    let expectedSha256: String?
    let isNew: Bool
    let onSaved: () -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var busy = false
    @State private var statusMessage: String?
    @State private var statusIsFailure = false

    init(
        connection: ConnectionStore,
        projectId: String,
        initialId: String,
        initialYaml: String,
        expectedSha256: String?,
        isNew: Bool,
        onSaved: @escaping () -> Void
    ) {
        self.connection = connection
        self.projectId = projectId
        _flowId = State(initialValue: initialId)
        _yaml = State(initialValue: initialYaml)
        self.expectedSha256 = expectedSha256
        self.isNew = isNew
        self.onSaved = onSaved
    }

    var body: some View {
        let trimmedId = flowId.trimmingCharacters(in: .whitespacesAndNewlines)
        NaraSheet(
            title: isNew ? "새 커스텀 흐름" : "작업 흐름 편집",
            onClose: { dismiss() },
            footerTitle: busy ? "저장 중…" : "저장",
            isFooterDisabled: busy || trimmedId.isEmpty || yaml.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
            onFooterAction: { save(id: trimmedId) }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if isNew {
                    NaraFormRow(label: "ID") {
                        TextField("예: my-flow", text: $flowId)
                            .autocorrectionDisabled()
                            #if os(iOS)
                            .textInputAutocapitalization(.never)
                            #endif
                            .accessibilityIdentifier("workflow-editor-id-field")
                    }
                } else {
                    Text(flowId)
                        .font(AgentFlowFont.ui.monospaced().weight(.semibold))
                }
                TextEditor(text: $yaml)
                    .font(AgentFlowFont.ui.monospaced())
                    .frame(minHeight: AgentFlowComponentSize.composerPanel)
                    .padding(AgentFlowSpace.u2)
                    .agentFlowCard()
                    .accessibilityIdentifier("workflow-editor-yaml-field")
                HStack(spacing: AgentFlowSpace.u2) {
                    Button("검사") { checkYaml() }
                        .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
                        .disabled(busy || yaml.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                        .accessibilityIdentifier("workflow-editor-check")
                }
                if let statusMessage {
                    NaraNote(
                        message: statusIsFailure ? "오류" : "검사 결과",
                        reason: statusMessage,
                        tone: statusIsFailure ? .failed : .neutral
                    )
                }
            }
        }
    }

    private func checkYaml() {
        busy = true
        statusMessage = nil
        Task {
            defer { busy = false }
            do {
                guard let client = connection.state.workspace?.workflowCompositionClient() else {
                    throw DomainError.noActiveProfile
                }
                let result = try await client.check(projectId: projectId, yaml: yaml)
                if result.valid {
                    statusIsFailure = false
                    statusMessage = "YAML 형식이 유효합니다."
                } else {
                    statusIsFailure = true
                    statusMessage = result.errors.isEmpty ? "YAML 형식을 확인하세요." : result.errors.joined(separator: "\n")
                }
            } catch DomainError.serverRefused(let code, let message) {
                statusIsFailure = true
                statusMessage = AfCompositionStartGate.refusalMessageKo(code: code, fallback: message)
            } catch {
                statusIsFailure = true
                statusMessage = (error as? DomainError)?.userFacingMessageKo ?? "검사에 실패했습니다."
            }
        }
    }

    private func save(id: String) {
        busy = true
        statusMessage = nil
        Task {
            defer { busy = false }
            do {
                guard let client = connection.state.workspace?.workflowCompositionClient() else {
                    throw DomainError.noActiveProfile
                }
                _ = try await client.save(
                    projectId: projectId,
                    id: id,
                    yaml: yaml,
                    expectedSha256: isNew ? nil : expectedSha256
                )
                onSaved()
                dismiss()
            } catch DomainError.serverRefused(let code, let message) {
                statusIsFailure = true
                statusMessage = AfCompositionStartGate.refusalMessageKo(code: code, fallback: message)
            } catch {
                statusIsFailure = true
                statusMessage = (error as? DomainError)?.userFacingMessageKo ?? "저장에 실패했습니다."
            }
        }
    }
}
