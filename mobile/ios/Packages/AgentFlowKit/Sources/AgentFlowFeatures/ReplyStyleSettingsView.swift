import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct ReplyStyleSettingsView: View {
    let client: WorkspaceClient
    @Environment(\.scenePhase) private var scenePhase
    @State private var settings: ReplyStyleSettings?
    @State private var draft = ""
    @State private var failure: String?
    @State private var busy = false
    @State private var reload = false
    @State private var confirming = false
    @State private var request: Task<Void, Never>?
    @State private var editor = PersonalDraftEditor()

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if let settings {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    SectionHeading(text: "개인 답장 예문")
                    Text("저장한 예문 \(settings.count)개 · 허용한 내 기기에서 함께 사용해요.").font(.footnote)
                    TextField("민감한 정보를 빼고 답장 예문을 입력하세요", text: $draft, axis: .vertical)
                        .textFieldStyle(.roundedBorder)
                        .onChange(of: draft) { _, _ in failure = nil }
                    if let failure { Text(failure).font(.footnote) }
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
            } else if let failure {
                Text(failure).font(.footnote)
                Button("다시 확인") { perform(.load) }.disabled(busy)
            }
            PersonalDraftSection(editor: editor, client: client, settings: settings)
        }
        .onAppear { perform(.load) }
        .onDisappear { reset() }
        .onChange(of: editor.denials) { _, _ in resetExamples() }
        .onChange(of: scenePhase) { _, phase in
            if phase == .background {
                editor.suspend()
            } else if phase == .active {
                guard editor.resume() else { return }
                refresh()
            }
        }
        .task {
            for await notice in client.personalAssistNotices() {
                guard !Task.isCancelled else { return }
                switch notice {
                case .accessRevoked:
                    reset()
                case .styleChanged:
                    editor.examplesChanged()
                    perform(.load)
                case .reconnected:
                    refresh()
                }
            }
        }
    }

    private func refresh() {
        editor.refresh(client, settings) { perform(.load) }
    }

    private func reset() {
        resetExamples()
        editor.clear()
    }

    private func resetExamples() {
        request?.cancel()
        failure = nil
        request = nil
        settings = nil
        draft = ""
        confirming = false
        busy = false
        reload = false
        editor.endExamplesChange()
    }

    private func perform(_ action: ReplyStyleAction) {
        guard !busy else {
            if case .load = action { reload = true }
            return
        }
        busy = true
        let mutation = if case .load = action { false } else { true }
        if mutation { editor.beginExamplesChange() }
        request = Task {
            do {
                let refreshed = try await client.replyStyle(action)
                guard !Task.isCancelled else { return }
                if editor.bind(refreshed) { draft = "" }
                settings = refreshed
                failure = nil
                if mutation {
                    draft = ""
                    editor.examplesChanged()
                }
                if !editor.confirmed { editor.recheck(client, refreshed) }
            } catch {
                guard !Task.isCancelled else { return }
                let cause = error as? ReplyStyleFailure
                if cause == .rejected, case .save = action {
                    failure = "예문을 저장하지 못했어요. 입력 내용을 확인하세요."
                } else {
                    settings = nil
                    draft = ""
                    confirming = false
                    if mutation { editor.examplesChanged() }
                    if cause == .denied {
                        failure = nil
                        editor.clear()
                    } else {
                        editor.hide()
                        switch action {
                        case .load: failure = failure ?? "예문 설정을 확인하지 못했어요."
                        case .save: failure = "예문 저장 결과를 확인하지 못했어요."
                        case .revoke: failure = "예문 철회 결과를 확인하지 못했어요."
                        }
                    }
                }
            }
            busy = false
            request = nil
            if mutation { editor.endExamplesChange() }
            if reload {
                reload = false
                perform(.load)
            }
        }
    }
}
