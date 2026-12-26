import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct BotMemoryEditSheet: View {
    private enum Field: Hashable {
        case title
        case body
    }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let viewModel: BotDashboardMemoryViewModel
    let save: (BotMemoryNoteEdit) async -> Bool
    @State private var edit: BotMemoryNoteEdit
    @FocusState private var focusedField: Field?

    init(
        note: BotMemoryNote,
        viewModel: BotDashboardMemoryViewModel,
        save: @escaping (BotMemoryNoteEdit) async -> Bool
    ) {
        self.viewModel = viewModel
        self.save = save
        _edit = State(initialValue: BotMemoryNoteEdit(note: note))
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let target = viewModel.editTarget(edit)
        let canSave = viewModel.canMutate && !viewModel.isMutating && edit.isComplete && target == .current
        NaraSheet(
            title: "봇 기억 수정",
            onClose: { if !viewModel.isMutating { dismiss() } },
            footerTitle: nil
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let error = viewModel.memoryError {
                    NaraNote(message: "기억을 저장하지 못했어요", reason: error, tone: .failed)
                }
                if target == .gone, let message = target.blockedMessageKo {
                    NaraNote(message: "저장할 수 없어요", reason: message, tone: .neutral)
                        .accessibilityIdentifier("bot-memory-edit-gone")
                }
                if case .changed(let latest) = target {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("다른 곳에서 바뀐 최신 내용")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        Text(latest.title)
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(latest.body)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                        Text(Self.details(latest))
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .accessibilityIdentifier("bot-memory-edit-latest-details")
                        Button("최신 내용을 확인했습니다") { edit.acceptLatest(latest) }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("bot-memory-edit-accept-latest")
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
                NaraForm(saveTitle: nil) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("제목")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        TextField(
                            "제목",
                            text: SafeTextInput.binding($edit.title, isLocked: viewModel.isMutating),
                            axis: .vertical
                        )
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .focused($focusedField, equals: .title)
                        .safeTextInputLocked(viewModel.isMutating, isFocused: focusedField == .title) {
                            if focusedField == .title { focusedField = nil }
                        }
                        .accessibilityIdentifier("bot-memory-edit-title")
                    }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        Text("내용")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        TextField(
                            "내용",
                            text: SafeTextInput.binding($edit.body, isLocked: viewModel.isMutating),
                            axis: .vertical
                        )
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg)
                        .lineLimit(3...12)
                        .focused($focusedField, equals: .body)
                        .safeTextInputLocked(viewModel.isMutating, isFocused: focusedField == .body) {
                            if focusedField == .body { focusedField = nil }
                        }
                        .accessibilityIdentifier("bot-memory-edit-body")
                    }
                    NaraFormRow(label: "상단 고정") {
                        Toggle("상단 고정", isOn: $edit.pinned)
                            .labelsHidden()
                            .disabled(viewModel.isMutating)
                    }
                }
                if !viewModel.canMutate {
                    NaraNote(
                        message: viewModel.mutationDisabledReason ?? "보기 전용 연결에서는 기억을 수정할 수 없어요.",
                        tone: .neutral
                    )
                }
                Button(viewModel.isMutating ? "저장 중…" : "저장") {
                    focusedField = nil
                    Task { if await save(edit) { dismiss() } }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(!canSave)
                .accessibilityIdentifier("bot-memory-edit-submit")
            }
            .padding(.bottom, AgentFlowSpace.u2)
        }
        .onChange(of: viewModel.isMutating, initial: true) { _, mutating in
            if SafeTextInput.shouldClearFocus(isLocked: mutating) {
                focusedField = nil
            }
        }
        .interactiveDismissDisabled(viewModel.isMutating)
    }

    static func details(_ note: BotMemoryNote) -> String {
        let expiry = note.expiresAt.map {
            UserFacingCopy.formatDateTimeKo(Date(timeIntervalSince1970: TimeInterval($0) / 1000))
        }
        return [
            "상단 고정: \(note.pinned ? "켜짐" : "꺼짐")",
            "우선순위: \(note.priority)",
            "범위: \(note.scopeRef ?? "없음")",
            "만료: \(expiry ?? "없음")"
        ].joined(separator: "\n")
    }
}
