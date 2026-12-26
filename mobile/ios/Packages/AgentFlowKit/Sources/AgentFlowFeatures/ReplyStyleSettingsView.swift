import Accessibility
import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct ReplyStyleSettingsView: View {
    let client: WorkspaceClient
    @Environment(\.scenePhase) private var scenePhase
    @State private var confirming = false
    @State private var authority = PersonalAssistAuthority(requiresConnection: true)
    @FocusState private var exampleFieldFocused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if let grant = authority.grant {
                examples(grant)
                PersonalDraftSection(authority: authority, grant: grant)
            } else if let failure = authority.failure {
                Text(failure).font(.footnote)
                Button { authority.retry() } label: { Text("다시 확인").frame(minHeight: 44) }
            }
        }
        .onAppear { authority.attach(client, suspended: scenePhase == .background) }
        .onDisappear { authority.detach() }
        .onChange(of: authority.gate.generation) { _, _ in confirming = false }
        .onChange(of: authority.announcement) { _, text in
            if let text { AccessibilityNotification.Announcement(text).post() }
        }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background {
                authority.suspend()
            } else if phase == .active {
                authority.resume()
            }
        }
        .task {
            for await notice in client.personalAssistNotices() {
                guard !Task.isCancelled else { return }
                authority.handle(notice)
            }
            if !Task.isCancelled {
                authority.handle(.disconnected)
            }
        }
    }

    private func examples(_ grant: PersonalAssistGrant) -> some View {
        let isInputLocked = !authority.canChangeExamples
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "개인 답장 예문")
            Text("저장한 예문 \(grant.settings.count)개 · 허용한 내 기기에서 함께 사용해요.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            NaraForm(
                saveTitle: "예문 저장",
                isSaveDisabled: isInputLocked || !grant.settings.canSave(authority.exampleText),
                onSave: {
                    exampleFieldFocused = false
                    authority.save(grant)
                }
            ) {
                TextField(
                    "민감한 정보를 빼고 답장 예문을 입력하세요",
                    text: SafeTextInput.binding(
                        get: { authority.exampleText },
                        set: { authority.typeExample($0, as: grant) },
                        isLocked: isInputLocked
                    ),
                    axis: .vertical
                )
                .textFieldStyle(.plain)
                .focused($exampleFieldFocused)
                .safeTextInputLocked(isInputLocked, isFocused: exampleFieldFocused) {
                    exampleFieldFocused = false
                }
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                if let notice = authority.exampleNotice {
                    NaraNote(message: notice, tone: .neutral)
                }
            }
            if grant.settings.count > 0 {
                Button("모두 삭제하고 철회", role: .destructive) {
                    exampleFieldFocused = false
                    confirming = true
                }
                    .buttonStyle(DangerButtonStyle())
                    .disabled(isInputLocked)
            }
        }
        .naraManagedAlert(
            model: confirming ? NaraAlertModel(
                id: "reply-style-revoke-all",
                title: "연결된 내 모든 기기에서 예문을 삭제할까요?",
                message: "저장한 답장 예문이 모두 지워지고 철회됩니다.",
                primaryLabel: "모두 삭제하고 철회",
                secondaryLabel: "취소",
                isDestructive: true
            ) : nil,
            onPrimary: {
                confirming = false
                authority.revokeExamples(grant)
            },
            onSecondary: {
                confirming = false
            }
        )
    }
}
