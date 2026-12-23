import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
final class CompactionSettingsModel {
    private(set) var policy: CompactionPolicy?
    private(set) var failure: String?
    private(set) var isSaving = false

    func load(_ client: WorkspaceClient) async {
        do {
            let loaded = try await client.compactionPolicy()
            guard !Task.isCancelled else { return }
            policy = loaded
            failure = nil
        } catch {
            guard !Task.isCancelled else { return }
            failure = UserFacingCopy.errorMessageKo(error)
        }
    }

    @discardableResult
    func apply(_ change: CompactionChange, _ client: WorkspaceClient) async -> Bool {
        guard !isSaving else { return false }
        isSaving = true
        defer { isSaving = false }
        do {
            policy = try await client.changeCompaction(change)
            failure = nil
            return true
        } catch {
            failure = UserFacingCopy.errorMessageKo(error)
            return false
        }
    }
}

struct CompactionSettings: View {
    enum Editor: String, Identifiable {
        case auto
        case idle

        var id: Self { self }
    }

    @Environment(\.colorScheme) private var colorScheme
    let client: WorkspaceClient
    let canWrite: Bool
    let isReadOnly: Bool
    @State private var model = CompactionSettingsModel()
    @State private var attempt = 0
    @State private var editor: Editor?

    private var canEdit: Bool { canWrite && !model.isSaving }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "대화 압축")
            if let failure = model.failure {
                InlineNotice(title: "압축 설정을 확인해 주세요", detail: failure)
                Button("다시 확인") { attempt += 1 }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(model.isSaving)
                    .accessibilityIdentifier("compaction-retry")
            }
            if let policy = model.policy {
                card(policy, palette: palette)
            } else if model.failure == nil {
                ProgressView("확인 중").frame(maxWidth: .infinity)
            }
        }
        .task(id: attempt) { await model.load(client) }
        .sheet(item: $editor) { editor in
            CompactionPercentEditor(editor: editor, policy: model.policy, model: model, client: client) { self.editor = nil }
        }
    }

    private func card(_ policy: CompactionPolicy, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            row(
                "자동 압축",
                (policy.autoPercent.map { "\($0)%가 차면 이전 내용을 요약해요." } ?? "모델에 맡겨요.") + " 봇 대화에는 적용되지 않아요. 대화마다 다르게 정하려면 그 대화의 문맥 사용량에서 바꿔요.",
                opens: .auto, palette: palette
            )
            if let idle = policy.idle {
                Divider()
                Toggle(isOn: Binding(
                    get: { idle.enabled },
                    set: { enabled in Task { await model.apply(.idleEnabled(enabled), client) } }
                )) {
                    label(
                        "쉬는 대화 미리 압축",
                        "1시간 넘게 쉰 긴 대화에 다시 말하면 전체 대신 요약과 최근 대화만 보내요. AI가 읽어 둔 파일은 다시 읽어야 할 수 있어요. 지금은 1시간 캐시를 쓴 Claude 대화에만 적용돼요.",
                        palette: palette
                    )
                }
                .toggleStyle(SurfaceSwitchStyle())
                .disabled(!canEdit)
                .padding(AgentFlowSpace.u3)
                .accessibilityIdentifier("compaction-idle-switch")
                if idle.enabled {
                    Divider()
                    row(
                        "압축할 대화", "\(idle.minUsedPercent)% 이상. 이보다 적게 찬 대화는 그대로 둬요.",
                        opens: .idle, palette: palette
                    )
                }
            }
            if !canWrite {
                Divider()
                label(
                    isReadOnly ? "보기 전용" : "연결 확인 필요",
                    isReadOnly
                        ? "이 기기는 보기만 할 수 있어요. 바꾸려면 승인·검토 권한으로 다시 연결해 주세요."
                        : "컴퓨터 연결을 확인한 뒤 바꿀 수 있어요.",
                    palette: palette
                )
                .padding(AgentFlowSpace.u3)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier(isReadOnly ? "compaction-read-only" : "compaction-disconnected")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func row(_ title: String, _ detail: String, opens target: Editor, palette: AgentFlowPalette) -> some View {
        Button { editor = target } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                label(title, detail, palette: palette)
                Spacer(minLength: 0)
                if canWrite {
                    Image(systemName: "chevron.right")
                        .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                        .foregroundStyle(palette.fg4)
                        .accessibilityHidden(true)
                }
            }
            .padding(AgentFlowSpace.u3)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactileCardButtonStyle())
        .disabled(!canEdit)
        .accessibilityIdentifier("compaction-\(target.rawValue)")
    }

    private func label(_ title: String, _ detail: String, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            Text(title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
            Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
    }
}

struct CompactionPercentEditor: View {
    let editor: CompactionSettings.Editor
    let model: CompactionSettingsModel
    let client: WorkspaceClient
    let close: () -> Void
    @State private var selected: Int?
    @State private var typed: String

    private let presets: [Int]
    private let range: ClosedRange<Int>

    init(
        editor: CompactionSettings.Editor, policy: CompactionPolicy?, model: CompactionSettingsModel, client: WorkspaceClient,
        close: @escaping () -> Void
    ) {
        self.editor = editor
        self.model = model
        self.client = client
        self.close = close
        let current: Int?
        let presets: [Int]
        switch editor {
        case .auto:
            presets = [40, 50, 75, 85]
            range = CompactionPolicy.percentRange
            current = policy?.autoPercent
        case .idle:
            presets = [40, 50, 75, 90]
            range = CompactionPolicy.Idle.percentRange
            current = policy?.idle?.minUsedPercent
        }
        self.presets = presets
        _selected = State(initialValue: current)
        _typed = State(initialValue: current.flatMap { presets.contains($0) ? nil : String($0) } ?? "")
    }

    private var change: CompactionChange? {
        let value = typed.isEmpty ? selected : Int(typed).flatMap { range.contains($0) ? $0 : nil }
        if let value { return editor == .auto ? .auto(value) : .idlePercent(value) }
        return editor == .auto && typed.isEmpty ? .auto(nil) : nil
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    if editor == .auto { choice("모델에 맡기기", nil) }
                    ForEach(presets, id: \.self) { choice("\($0)%", $0) }
                    TextField("직접 입력 (\(range.lowerBound)–\(range.upperBound)%)", text: $typed)
                        #if os(iOS)
                        .keyboardType(.numberPad)
                        #endif
                        .accessibilityIdentifier("compaction-percent-input")
                } footer: {
                    Text(editor == .auto ? "대화가 이만큼 차면 이전 내용을 요약해서 자리를 비워요." : "이보다 적게 찬 대화는 그대로 둬요.")
                }
                if let failure = model.failure {
                    InlineNotice(title: "저장하지 못했어요", detail: failure)
                }
            }
            .disabled(model.isSaving)
            .navigationTitle(editor == .auto ? "자동 압축" : "압축할 대화")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소", action: close) }
                ToolbarItem(placement: .confirmationAction) {
                    Button("저장", action: save)
                        .disabled(change == nil || model.isSaving)
                        .accessibilityIdentifier("compaction-percent-save")
                }
            }
        }
        .presentationDetents([.medium, .large])
    }

    private func choice(_ title: String, _ value: Int?) -> some View {
        let isSelected = typed.isEmpty && selected == value
        return Button {
            selected = value
            typed = ""
        } label: {
            HStack {
                Text(title)
                Spacer(minLength: 0)
                if isSelected { Image(systemName: "checkmark").accessibilityHidden(true) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("compaction-percent-\(value.map(String.init) ?? "model")")
    }

    private func save() {
        guard let change else { return }
        Task { if await model.apply(change, client) { close() } }
    }
}
