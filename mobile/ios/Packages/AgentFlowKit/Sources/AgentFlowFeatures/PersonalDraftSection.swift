import Accessibility
import AgentFlowData
import AgentFlowDesignSystem
import SwiftUI

struct PersonalDraftSection: View {
    let editor: PersonalDraftEditor
    let client: WorkspaceClient
    let settings: ReplyStyleSettings?

    var body: some View {
        if editor.confirmed, settings != nil || editor.opened {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: editor.state == nil ? "개인 답장 작성" : "개인 답장 초안")
                if let draft = editor.state {
                    fields(draft)
                } else if editor.opened {
                    requestFields
                } else {
                    Text("초안을 만들어도 답장은 발송하지 않아요.").font(.footnote)
                    action("답장 초안 작성") { editor.reopen(true) }.buttonStyle(.bordered)
                }
                if let status { Text(status).font(.footnote) }
            }
            .padding()
            .agentFlowCard()
            .onChange(of: status) { _, text in
                if let text { AccessibilityNotification.Announcement(text).post() }
            }
        } else if editor.recheckFailed, let settings {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("접근 권한을 확인하지 못해 초안을 숨겼어요.").font(.footnote)
                action("다시 확인") { editor.recheck(client, settings) }.buttonStyle(.bordered)
            }
            .padding()
            .agentFlowCard()
        }
    }

    private var status: String? {
        guard let draft = editor.state else {
            return editor.creating ? "초안을 만들고 있어요." : editor.requestNotice
        }
        switch draft.phase {
        case .pending: return "말투를 적용하고 있어요."
        case .applied: return "이 초안에 말투를 적용했어요."
        case .ready, .closed: return draft.notice?.text
        }
    }

    @ViewBuilder
    private var requestFields: some View {
        Text("초안 만들기를 누르면 여기에 입력한 내용만 AI 모델에 보내요. 1000자까지 쓸 수 있어요. 답장은 발송하지 않아요.")
            .font(.footnote)
        TextField(
            "답장에 담을 내용을 입력하세요",
            text: Binding(get: { editor.input }, set: { editor.type($0) }),
            axis: .vertical
        )
        .textFieldStyle(.roundedBorder)
        .disabled(editor.creating)
        action("초안 만들기") {
            if let settings { editor.create(client, settings) }
        }
        .buttonStyle(.borderedProminent)
        .disabled(editor.creating || settings?.canRequestDraft(editor.input) != true)
        action("작성 닫기") { editor.clear() }.buttonStyle(.bordered)
    }

    @ViewBuilder
    private func fields(_ draft: PersonalDraftState) -> some View {
        let version = draft.version
        Text("이번만 적용을 누르면 저장한 예문과 이 초안을 AI 모델에 보내요. 답장은 발송하지 않아요. 초안을 직접 고치면 말투를 적용할 수 없어요.")
            .font(.footnote)
        TextField(
            "개인 답장 초안",
            text: Binding(get: { editor.state?.body ?? "" }, set: { editor.edit(at: version, $0) }),
            axis: .vertical
        )
        .textFieldStyle(.roundedBorder)
        .id(version.source.requestId)
        action("이번만 적용") {
            if let settings { editor.apply(client, settings, at: version) }
        }
        .buttonStyle(.borderedProminent)
        .disabled(settings == nil || editor.examplesLocked || draft.phase != .ready)
        if draft.phase == .pending {
            action("적용 취소") { editor.cancelApply() }.buttonStyle(.bordered)
        }
        if draft.phase == .applied {
            action("되돌리기") { editor.undo(at: version) }.buttonStyle(.bordered)
        }
        action("초안 버리고 새로 작성") { editor.reopen(true) }.buttonStyle(.bordered)
    }

    private func action(_ title: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) { Text(title).frame(minHeight: 44) }
    }
}
