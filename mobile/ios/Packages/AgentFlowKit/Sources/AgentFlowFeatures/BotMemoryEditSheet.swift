import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct BotMemoryEditSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let note: BotMemoryNote
    let viewModel: BotDashboardMemoryViewModel
    let save: (BotMemoryNoteEdit) async -> Bool
    @State private var edit: BotMemoryNoteEdit

    init(
        note: BotMemoryNote,
        viewModel: BotDashboardMemoryViewModel,
        save: @escaping (BotMemoryNoteEdit) async -> Bool
    ) {
        self.note = note
        self.viewModel = viewModel
        self.save = save
        _edit = State(initialValue: BotMemoryNoteEdit(note: note))
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let latest = viewModel.memoryNotes.first { $0.noteId == note.noteId }
        NavigationStack {
            Form {
                if let error = viewModel.memoryError {
                    Section {
                        RefusalNoticeBanner(title: "기억을 저장하지 못했습니다", detail: error)
                    }
                }
                if let latest, latest.rev != edit.expectedRev {
                    Section("다른 곳에서 바뀐 최신 내용") {
                        Text(latest.title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                        Text(latest.body).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                        Button("최신 내용을 확인했습니다") { edit.expectedRev = latest.rev }
                            .accessibilityIdentifier("bot-memory-edit-accept-latest")
                    }
                }
                Section("기억 내용") {
                    TextField("제목", text: $edit.title, axis: .vertical)
                        .accessibilityIdentifier("bot-memory-edit-title")
                    TextField("내용", text: $edit.body, axis: .vertical)
                        .lineLimit(3...12)
                        .accessibilityIdentifier("bot-memory-edit-body")
                    Toggle("상단 고정", isOn: $edit.pinned)
                }
                .disabled(viewModel.isMutating)
                if !viewModel.canMutate {
                    Section {
                        Text(viewModel.mutationDisabledReason ?? "보기 전용 연결에서는 기억을 수정할 수 없습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                }
            }
            .navigationTitle("봇 기억 수정")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소") { dismiss() }
                        .disabled(viewModel.isMutating)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(viewModel.isMutating ? "저장 중…" : "저장") {
                        Task { if await save(edit) { dismiss() } }
                    }
                    .disabled(!viewModel.canMutate || viewModel.isMutating || !edit.isComplete)
                    .accessibilityIdentifier("bot-memory-edit-submit")
                }
            }
        }
        .interactiveDismissDisabled(viewModel.isMutating)
    }
}
