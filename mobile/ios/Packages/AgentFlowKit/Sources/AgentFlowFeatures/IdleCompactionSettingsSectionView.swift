import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct IdleCompactionSettingsSectionView: View {
    let connection: ConnectionStore
    @State private var loaded: WorkspaceClient.IdleCompactionSettings?
    @State private var enabledDraft = false
    @State private var minUsedDraft = WorkspaceClient.IdleCompactionSettings.defaultMinUsedPercent
    @State private var isLoading = false
    @State private var isSaving = false
    @State private var errorMessage: String?
    @State private var savedMessage: String?

    static let scopeNote = "1시간 캐시를 기록한 Claude 대화에서만 작동합니다."
    static let readonlyNote = "보기 전용 연결에서는 변경할 수 없습니다."

    var body: some View {
        let scope = DirectoryScope(connection.state)
        let canEdit = connection.state.canEditWorkspace && connection.state.activeProfile?.scope != .readonly
        Group {
            if let loaded {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    SectionHeading(text: "쉬는 대화 미리 압축")
                    NaraForm(
                        summaryLine: canEdit ? Self.scopeNote : "\(Self.scopeNote) \(Self.readonlyNote)",
                        saveTitle: canEdit ? (isSaving ? "저장 중…" : "압축 설정 저장") : nil,
                        isSaveDisabled: isSaving || (enabledDraft == loaded.enabled && minUsedDraft == loaded.minUsedPercent),
                        onSave: canEdit ? { Task { await save(expectedScope: scope) } } : nil
                    ) {
                        NaraFormRow(label: "쉬는 대화 미리 압축") {
                            Toggle("쉬는 대화 미리 압축", isOn: $enabledDraft)
                                .labelsHidden()
                                .disabled(!canEdit || isSaving)
                                .accessibilityIdentifier("idle-compact-enabled-toggle")
                        }
                        NaraFormRow(label: "기준 사용량") {
                            Stepper(
                                "\(minUsedDraft)%",
                                value: $minUsedDraft,
                                in: WorkspaceClient.IdleCompactionSettings.minUsedPercentRange
                            )
                            .disabled(!canEdit || isSaving || !enabledDraft)
                            .accessibilityIdentifier("idle-compact-min-used-stepper")
                        }
                    }
                    if let errorMessage {
                        NaraNote(message: "압축 설정을 저장하지 못했습니다", reason: errorMessage, tone: .failed)
                            .accessibilityIdentifier("idle-compact-error-note")
                    }
                    if let savedMessage {
                        NaraNote(message: savedMessage, tone: .neutral)
                            .accessibilityIdentifier("idle-compact-saved-note")
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("idle-compact-settings-section")
            } else if isLoading {
                EmptyView()
            }
        }
        .task(id: scope) {
            await load(expectedScope: scope)
        }
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace else {
            loaded = nil
            errorMessage = nil
            savedMessage = nil
            return
        }
        isLoading = true
        defer { isLoading = false }
        do {
            let value = try await client.fetchIdleCompactionSettings()
            guard DirectoryScope(connection.state) == expectedScope else { return }
            loaded = value
            if let value {
                enabledDraft = value.enabled
                minUsedDraft = value.minUsedPercent
            }
            errorMessage = nil
            savedMessage = nil
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            loaded = nil
            errorMessage = nil
        }
    }

    @MainActor
    private func save(expectedScope: DirectoryScope) async {
        guard let previous = loaded,
              let client = connection.state.workspace else { return }
        isSaving = true
        errorMessage = nil
        savedMessage = nil
        defer { isSaving = false }
        do {
            let saved = try await client.updateIdleCompactionSettings(
                enabled: enabledDraft,
                minUsedPercent: minUsedDraft
            )
            guard DirectoryScope(connection.state) == expectedScope else { return }
            loaded = saved
            enabledDraft = saved.enabled
            minUsedDraft = saved.minUsedPercent
            savedMessage = "저장됨"
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            enabledDraft = previous.enabled
            minUsedDraft = previous.minUsedPercent
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "압축 설정을 저장하지 못했습니다."
        }
    }
}
