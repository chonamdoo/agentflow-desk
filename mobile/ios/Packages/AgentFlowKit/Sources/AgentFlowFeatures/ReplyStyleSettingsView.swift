import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct ReplyStyleSettingsView: View {
    let client: WorkspaceClient
    @State private var settings: ReplyStyleSettings?
    @State private var draft = ""
    @State private var busy = false
    @State private var confirming = false
    @State private var request: Task<Void, Never>?

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if let settings {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    SectionHeading(text: "개인 답장 예문")
                    Text("저장한 예문 \(settings.count)개 · 허용한 내 기기에서 함께 사용해요.").font(.footnote)
                    TextField("민감한 정보를 빼고 답장 예문을 입력하세요", text: $draft, axis: .vertical)
                        .textFieldStyle(.roundedBorder)
                    Button("예문 저장") { perform(.save(settings, draft)) }
                        .buttonStyle(.borderedProminent)
                        .disabled(!settings.canSave(draft))
                    if settings.count > 0 {
                        Button("모두 삭제하고 철회", role: .destructive) { confirming = true }
                            .confirmationDialog("연결된 내 모든 기기에서 예문을 삭제할까요?", isPresented: $confirming, titleVisibility: .visible) {
                                Button("모두 삭제하고 철회", role: .destructive) { perform(.revoke(settings)) }
                            }
                    }
                }.disabled(busy).padding().agentFlowCard()
            }
        }
        .task {
            let loaded = try? await client.replyStyle(.load)
            guard !Task.isCancelled else { return }
            settings = loaded
        }
        .onDisappear {
            request?.cancel()
            request = nil
            settings = nil
            draft = ""
            confirming = false
            busy = false
        }
    }

    private func perform(_ action: ReplyStyleAction) {
        guard !busy else { return }
        busy = true
        request = Task {
            let refreshed = try? await client.replyStyle(action)
            guard !Task.isCancelled else { return }
            settings = refreshed
            draft = ""
            busy = false
            request = nil
        }
    }
}
