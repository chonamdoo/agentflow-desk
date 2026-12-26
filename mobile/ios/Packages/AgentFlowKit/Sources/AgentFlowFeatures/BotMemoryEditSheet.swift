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
        NavigationStack {
            Form {
                if let error = viewModel.memoryError {
                    Section {
                        RefusalNoticeBanner(title: "기억을 저장하지 못했습니다", detail: error)
                    }
                }
                if target == .gone, let message = target.blockedMessageKo {
                    Section {
                        InlineNotice(title: "저장할 수 없습니다", detail: message)
                            .accessibilityIdentifier("bot-memory-edit-gone")
                    }
                }
                if case .changed(let latest) = target {
                    Section("다른 곳에서 바뀐 최신 내용") {
                        Text(latest.title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                        Text(latest.body).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                        Text(Self.details(latest))
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .accessibilityIdentifier("bot-memory-edit-latest-details")
                        Button("최신 내용을 확인했습니다") { edit.acceptLatest(latest) }
                            .accessibilityIdentifier("bot-memory-edit-accept-latest")
                    }
                }
                Section("기억 내용") {
                    TextField(
                        "제목",
                        text: SafeTextInput.binding($edit.title, isLocked: viewModel.isMutating),
                        axis: .vertical
                    )
                    .focused($focusedField, equals: .title)
                    .safeTextInputLocked(viewModel.isMutating, isFocused: focusedField == .title) {
                        if focusedField == .title { focusedField = nil }
                    }
                    .accessibilityIdentifier("bot-memory-edit-title")
                    TextField(
                        "내용",
                        text: SafeTextInput.binding($edit.body, isLocked: viewModel.isMutating),
                        axis: .vertical
                    )
                    .lineLimit(3...12)
                    .focused($focusedField, equals: .body)
                    .safeTextInputLocked(viewModel.isMutating, isFocused: focusedField == .body) {
                        if focusedField == .body { focusedField = nil }
                    }
                    .accessibilityIdentifier("bot-memory-edit-body")
                    Toggle("상단 고정", isOn: $edit.pinned)
                        .disabled(viewModel.isMutating)
                }
                if !viewModel.canMutate {
                    Section {
                        Text(viewModel.mutationDisabledReason ?? "보기 전용 연결에서는 기억을 수정할 수 없습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
            }
            .onChange(of: viewModel.isMutating, initial: true) { _, mutating in
                if SafeTextInput.shouldClearFocus(isLocked: mutating) {
                    focusedField = nil
                }
            }
            .navigationTitle("봇 기억 수정")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소") {
                        focusedField = nil
                        dismiss()
                    }
                    .disabled(viewModel.isMutating)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(viewModel.isMutating ? "저장 중…" : "저장") {
                        focusedField = nil
                        Task { if await save(edit) { dismiss() } }
                    }
                    .disabled(!viewModel.canMutate || viewModel.isMutating || !edit.isComplete || target != .current)
                    .accessibilityIdentifier("bot-memory-edit-submit")
                }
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
