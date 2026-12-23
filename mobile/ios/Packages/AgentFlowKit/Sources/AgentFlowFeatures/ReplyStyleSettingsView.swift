import Accessibility
import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct ReplyStyleSettingsView: View {
    let client: WorkspaceClient
    @Environment(\.scenePhase) private var scenePhase
    @State private var confirming = false
    @State private var authority = PersonalAssistAuthority(requiresConnection: true)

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
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "개인 답장 예문")
            Text("저장한 예문 \(grant.settings.count)개 · 허용한 내 기기에서 함께 사용해요.").font(.footnote)
            TextField(
                "민감한 정보를 빼고 답장 예문을 입력하세요",
                text: Binding(get: { authority.exampleText }, set: { authority.typeExample($0, as: grant) }),
                axis: .vertical
            )
            .textFieldStyle(.roundedBorder)
            if let notice = authority.exampleNotice { Text(notice).font(.footnote) }
            Button { authority.save(grant) } label: { Text("예문 저장").frame(minHeight: 44) }
                .buttonStyle(.borderedProminent)
                .disabled(!grant.settings.canSave(authority.exampleText))
            if grant.settings.count > 0 {
                Button(role: .destructive) { confirming = true } label: { Text("모두 삭제하고 철회").frame(minHeight: 44) }
                    .alert("연결된 내 모든 기기에서 예문을 삭제할까요?", isPresented: $confirming) {
                        Button("모두 삭제하고 철회", role: .destructive) { authority.revokeExamples(grant) }
                        Button("취소", role: .cancel) {}
                    }
            }
        }
        .disabled(!authority.canChangeExamples)
        .padding()
        .agentFlowCard()
    }
}
