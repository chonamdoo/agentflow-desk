import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct SwarmPlanSection: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let projectId: String
    private let authContextKey: String?
    private let canMutate: Bool
    private let refreshTrigger: UInt64
    private let repository: (any SwarmBatchRepository)?
    private let onProposedChange: ((Bool) -> Void)?
    @State private var viewModel: SwarmPlanViewModel
    @State private var expandedBatchIds: Set<String> = []
    @State private var pendingRejectBatch: SwarmPlanBatch?
    @State private var editingBatch: SwarmPlanBatch?
    @State private var editingSlices: [SwarmPlanSliceEdit] = []
    @State private var activeEditSheetId: String?

    static func rejectAlertModel() -> NaraAlertModel {
        NaraAlertModel(
            id: Self.rejectAlertId,
            title: "병렬 계획을 거절할까요?",
            message: "이 계획은 실행되지 않아요. 필요하면 PM에게 새 계획을 요청할 수 있어요.",
            primaryLabel: "거절",
            secondaryLabel: "닫기",
            isDestructive: true
        )
    }

    private static let rejectAlertId = "swarm-plan-reject-confirm"
    private static let editSheetId = "swarm-plan-edit-sheet"

    public init(
        projectId: String,
        authContextKey: String? = nil,
        canMutate: Bool,
        refreshTrigger: UInt64 = 0,
        repository: (any SwarmBatchRepository)?,
        viewModel: SwarmPlanViewModel = SwarmPlanViewModel(),
        onProposedChange: ((Bool) -> Void)? = nil
    ) {
        self.projectId = projectId
        self.authContextKey = authContextKey
        self.canMutate = canMutate
        self.refreshTrigger = refreshTrigger
        self.repository = repository
        self._viewModel = State(initialValue: viewModel)
        self.onProposedChange = onProposedChange
    }

    private var loadTaskKey: String {
        "\(projectId)|\(authContextKey ?? "offline")|\(refreshTrigger)"
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let loadError = viewModel.loadError {
                NaraNote(
                    message: "병렬 계획을 불러오지 못했어요",
                    reason: loadError,
                    tone: .failed,
                    actionTitle: NaraCopy.retryAction,
                    actionIdentifier: "swarm-plan-reload-button",
                    onAction: {
                        Task {
                            await viewModel.load(
                                projectId: projectId,
                                authContextKey: authContextKey,
                                repository: repository
                            )
                        }
                    }
                )
                .accessibilityIdentifier("swarm-plan-load-error")
            }

            if let actionError = viewModel.actionError {
                NaraNote(message: actionError, tone: .failed)
                    .accessibilityIdentifier("swarm-plan-action-error")
            }

            if let actionNotice = viewModel.actionNotice {
                NaraNote(message: actionNotice, tone: .neutral)
                    .accessibilityIdentifier("swarm-plan-action-notice")
            }

            ForEach(viewModel.batches) { batch in
                batchCard(batch, palette: palette)
            }
        }
        .task(id: loadTaskKey) {
            guard repository != nil else { return }
            await viewModel.load(
                projectId: projectId,
                authContextKey: authContextKey,
                repository: repository
            )
        }
        .onChange(of: viewModel.batches.contains(where: \.isProposed), initial: true) { _, hasProposed in
            onProposedChange?(hasProposed)
        }
        .onDisappear {
            onProposedChange?(false)
        }
        .sheet(isPresented: Binding(
            get: { editingBatch != nil },
            set: { if !$0 { closeEditSheet() } }
        )) {
            if let batch = editingBatch {
                SwarmPlanEditSheet(
                    batch: batch,
                    slices: $editingSlices,
                    isSaving: viewModel.inFlightBatchId == batch.batchId,
                    canMutate: canMutate,
                    errorMessage: viewModel.actionError,
                    onClose: { closeEditSheet() },
                    onSave: {
                        let submitted = editingSlices
                        Task {
                            let ok = await viewModel.revise(
                                batch: batch,
                                edits: submitted,
                                projectId: projectId,
                                authContextKey: authContextKey,
                                repository: repository,
                                canMutate: canMutate
                            )
                            if ok || SwarmPlanErrorCopy.shouldReloadAfterError(code: viewModel.lastActionErrorCode) {
                                closeEditSheet()
                            }
                        }
                    }
                )
            }
        }
        .naraManagedAlert(
            model: pendingRejectBatch.map { _ in Self.rejectAlertModel() },
            onPrimary: {
                guard let target = pendingRejectBatch else { return }
                pendingRejectBatch = nil
                Task {
                    await viewModel.reject(
                        batch: target,
                        projectId: projectId,
                        authContextKey: authContextKey,
                        repository: repository,
                        canMutate: canMutate
                    )
                }
            },
            onSecondary: {
                pendingRejectBatch = nil
            }
        )
        .onDisappear {
            pendingRejectBatch = nil
            closeEditSheet()
        }
    }

    static func isActionDisabled(canMutate: Bool, inFlightBatchId: String?) -> Bool {
        !canMutate || inFlightBatchId != nil
    }

    @ViewBuilder
    private func batchCard(_ batch: SwarmPlanBatch, palette: AgentFlowPalette) -> some View {
        let isThisBatchBusy = viewModel.inFlightBatchId == batch.batchId
        let isDisabled = Self.isActionDisabled(canMutate: canMutate, inFlightBatchId: viewModel.inFlightBatchId)
        let isExpanded = batch.isProposed || expandedBatchIds.contains(batch.batchId)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("병렬 계획")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("조각 \(batch.slices.count)개 · \(String(batch.planSha.prefix(8)))")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
                Spacer(minLength: AgentFlowSpace.u2)
                StatusPill(text: batch.stateLabelKo, tone: batch.statusTone)
            }

            if !canMutate && (batch.isProposed || !batch.retryableSliceRefs.isEmpty) {
                NaraNote(
                    message: "이 상태에서는 계획을 바꿀 수 없어요",
                    reason: "읽기 전용이거나 정지·오프라인 상태예요.",
                    tone: .neutral
                )
            }

            if isExpanded {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                    ForEach(Array(batch.slices.enumerated()), id: \.element.id) { index, slice in
                        if index > 0 {
                            AgentFlowGroupedRowDivider(leadingInset: 0)
                        }
                        SwarmPlanSliceRow(slice: slice)
                    }
                }
                .onChange(of: batch.compositionViewKey, initial: true) { _, _ in
                    viewModel.markCompositionsShown(for: batch)
                }
            } else {
                Button("조각 \(batch.slices.count)개 펼치기") {
                    expandedBatchIds.insert(batch.batchId)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            }

            if batch.isProposed {
                actionButtonsForProposed(batch: batch, isBusy: isThisBatchBusy, isDisabled: isDisabled)
            } else if !batch.retryableSliceRefs.isEmpty {
                Button(isThisBatchBusy ? "다시 시도 중..." : "실패한 조각 다시 시도 (\(batch.retryableSliceRefs.count))") {
                    Task {
                        await viewModel.retry(
                            batch: batch,
                            sliceRefs: batch.retryableSliceRefs,
                            projectId: projectId,
                            authContextKey: authContextKey,
                            repository: repository,
                            canMutate: canMutate
                        )
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("swarm-plan-retry-\(batch.batchId)")
            }
        }
        .padding(AgentFlowSpace.u3_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(cornerRadius: AgentFlowRadius.xl)
        .accessibilityIdentifier("swarm-plan-card-\(batch.batchId)")
    }

    @ViewBuilder
    private func actionButtonsForProposed(batch: SwarmPlanBatch, isBusy: Bool, isDisabled: Bool) -> some View {
        VStack(spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Button(isBusy ? "처리 중..." : "승인") {
                    Task {
                        await viewModel.approve(
                            batch: batch,
                            projectId: projectId,
                            authContextKey: authContextKey,
                            repository: repository,
                            canMutate: canMutate
                        )
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("swarm-plan-approve-\(batch.batchId)")

                Button("수정") {
                    openEditSheet(for: batch)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(isDisabled)
                .accessibilityIdentifier("swarm-plan-edit-\(batch.batchId)")
            }

            Button("거절") {
                requestRejectConfirmation(for: batch)
            }
            .buttonStyle(DangerButtonStyle())
            .disabled(isDisabled)
            .accessibilityIdentifier("swarm-plan-reject-\(batch.batchId)")
        }
    }

    private func requestRejectConfirmation(for batch: SwarmPlanBatch) {
        guard viewModel.inFlightBatchId == nil else { return }
        pendingRejectBatch = batch
    }

    private func openEditSheet(for batch: SwarmPlanBatch) {
        guard viewModel.inFlightBatchId == nil else { return }
        if let sheetCoordinator {
            guard sheetCoordinator.presentSheet(id: Self.editSheetId) else { return }
            activeEditSheetId = Self.editSheetId
        }
        viewModel.clearActionFeedback()
        editingSlices = batch.slices.map(SwarmPlanSliceEdit.init(slice:))
        editingBatch = batch
    }

    private func closeEditSheet() {
        editingBatch = nil
        editingSlices = []
        if let sheetId = activeEditSheetId {
            activeEditSheetId = nil
            sheetCoordinator?.dismissSheet(id: sheetId)
        }
    }
}

public struct SwarmPlanSliceRow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let slice: SwarmPlanSlice

    public init(slice: SwarmPlanSlice) {
        self.slice = slice
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                Text(slice.ref)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u1)
                StatusPill(text: slice.stateLabelKo, tone: slice.statusTone)
            }

            if !slice.task.isEmpty {
                Text(slice.task)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            metadataLine(label: "도구", value: "\(slice.provider) · \(slice.model)", palette: palette)
            metadataLine(label: "노력", value: slice.effortDisplayLabel, palette: palette)

            if !slice.ownedPaths.isEmpty {
                metadataLine(label: "경로", value: slice.ownedPaths.joined(separator: ", "), palette: palette)
            }

            if !slice.acceptanceCommand.isEmpty {
                metadataLine(label: "확인 명령", value: slice.acceptanceCommand, palette: palette)
            }

            if let composition = slice.composition {
                let dispositionSuffix = composition.dispositionLabelKo.map { " · \($0)" } ?? ""
                let detail = "\(composition.label)\(dispositionSuffix) · \(composition.filename) · \(composition.sha256Prefix)"
                metadataLine(label: "흐름", value: detail, palette: palette)
            } else {
                metadataLine(label: "흐름", value: "없음", palette: palette)
            }
        }
        .accessibilityElement(children: .combine)
    }

    private func metadataLine(label: String, value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Text(label)
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .frame(minWidth: AgentFlowComponentSize.controlLg, alignment: .leading)
            Text(value)
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct SwarmPlanEditSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let batch: SwarmPlanBatch
    @Binding var slices: [SwarmPlanSliceEdit]
    let isSaving: Bool
    let canMutate: Bool
    let errorMessage: String?
    let onClose: () -> Void
    let onSave: () -> Void
    @FocusState private var focusedField: String?

    static func canSaveEdits(
        slices: [SwarmPlanSliceEdit],
        canMutate: Bool,
        isSaving: Bool
    ) -> Bool {
        guard canMutate, !isSaving, !slices.isEmpty else { return false }
        return slices.allSatisfy { slice in
            let effortValid: Bool = {
                if case .set(let value) = slice.effort {
                    return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
                return true
            }()
            let compositionValid: Bool = {
                if case .set(let value) = slice.composition {
                    return !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                }
                return true
            }()
            let commandValid = (slice.completion ?? "checks") != "checks"
                || !slice.acceptanceCommand.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            return !slice.task.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !slice.provider.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && !slice.model.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                && effortValid
                && compositionValid
                && commandValid
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "병렬 계획 수정",
            onClose: {
                focusedField = nil
                onClose()
            },
            footerTitle: isSaving ? "저장 중..." : "수정 저장",
            isFooterDisabled: !Self.canSaveEdits(slices: slices, canMutate: canMutate, isSaving: isSaving),
            onFooterAction: {
                focusedField = nil
                onSave()
            }
        ) {
            editorContent(palette: palette)
        }
    }

    @ViewBuilder
    func editorContent(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            if let errorMessage, !errorMessage.isEmpty {
                NaraNote(message: errorMessage, tone: .failed)
                    .accessibilityIdentifier("swarm-plan-edit-error")
            }
            ForEach(slices.indices, id: \.self) { index in
                if index > 0 {
                    AgentFlowGroupedRowDivider(leadingInset: 0)
                }
                sliceEditor(index: index, palette: palette)
            }
        }
        .padding(.top, AgentFlowSpace.u2)
    }

    @ViewBuilder
    private func sliceEditor(index: Int, palette: AgentFlowPalette) -> some View {
        let original = batch.slices.indices.contains(index) ? batch.slices[index] : nil
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(slices[index].ref)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)

            labeledTextField(
                title: "작업 내용",
                placeholder: "작업 내용을 입력해 주세요",
                text: $slices[index].task,
                focusKey: "task-\(index)",
                axis: .vertical,
                palette: palette
            )

            labeledTextField(
                title: "실행 도구",
                placeholder: "예: claude",
                text: $slices[index].provider,
                focusKey: "provider-\(index)",
                palette: palette
            )

            labeledTextField(
                title: "모델",
                placeholder: "예: sonnet",
                text: $slices[index].model,
                focusKey: "model-\(index)",
                palette: palette
            )

            labeledTextField(
                title: "확인 명령",
                placeholder: "예: swift test",
                text: $slices[index].acceptanceCommand,
                focusKey: "cmd-\(index)",
                palette: palette
            )

            optionalFieldEditor(
                title: "노력 (\(original?.effortDisplayLabel ?? "기본"))",
                placeholder: "예: high",
                selection: $slices[index].effort,
                focusKey: "effort-\(index)",
                palette: palette
            )

            optionalFieldEditor(
                title: "흐름 (\(original?.composition?.label ?? "없음"))",
                placeholder: "예: .agent-flow/compositions/demo.yaml",
                selection: $slices[index].composition,
                focusKey: "composition-\(index)",
                palette: palette
            )
        }
    }

    private func labeledTextField(
        title: String,
        placeholder: String,
        text: Binding<String>,
        focusKey: String,
        axis: Axis = .horizontal,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            TextField(placeholder, text: text, axis: axis)
                .textFieldStyle(.roundedBorder)
                .focused($focusedField, equals: focusKey)
        }
    }

    @ViewBuilder
    private func optionalFieldEditor(
        title: String,
        placeholder: String,
        selection: Binding<SwarmPlanOptionalEdit>,
        focusKey: String,
        palette: AgentFlowPalette
    ) -> some View {
        let modeBinding = Binding<Int>(
            get: {
                switch selection.wrappedValue {
                case .keep: return 0
                case .clear: return 1
                case .set: return 2
                }
            },
            set: { next in
                switch next {
                case 0: selection.wrappedValue = .keep
                case 1: selection.wrappedValue = .clear
                default:
                    if case .set = selection.wrappedValue { return }
                    selection.wrappedValue = .set("")
                }
            }
        )
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
            Picker(title, selection: modeBinding) {
                Text("유지").tag(0)
                Text("지우기").tag(1)
                Text("변경").tag(2)
            }
            .labelsHidden()
            .pickerStyle(.segmented)
            if case .set(let value) = selection.wrappedValue {
                TextField(
                    placeholder,
                    text: Binding(
                        get: { value },
                        set: { selection.wrappedValue = .set($0) }
                    )
                )
                .textFieldStyle(.roundedBorder)
                .focused($focusedField, equals: focusKey)
            }
        }
    }
}
