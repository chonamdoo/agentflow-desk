import AgentFlowDesignSystem
import SwiftUI

struct PersonalDraftSection: View {
    let authority: PersonalAssistAuthority
    let grant: PersonalAssistGrant
    @FocusState private var inputFocused: Bool

    private var editor: PersonalDraftEditor { authority.editor }

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: editor.state == nil ? "개인 답장 작성" : "개인 답장 초안")
            if let draft = editor.state {
                fields(draft)
            } else if editor.opened {
                requestFields
            } else {
                Text("초안을 만들어도 답장은 발송하지 않아요.").font(.footnote)
                action("답장 초안 작성") { authority.open(grant) }.buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            }
            if let status = editor.status { Text(status).font(.footnote) }
        }
        .padding()
        .agentFlowCard()
    }

    @ViewBuilder
    private var requestFields: some View {
        Text("초안 만들기를 누르면 여기에 입력한 내용만 AI 모델에 보내요. 1000자까지 쓸 수 있어요. 답장은 발송하지 않아요.")
            .font(.footnote)
        TextField(
            "답장에 담을 내용을 입력하세요",
            text: SafeTextInput.binding(
                get: { authority.editor.input },
                set: { authority.type($0, as: grant) },
                isLocked: editor.creating
            ),
            axis: .vertical
        )
        .textFieldStyle(.roundedBorder)
        .focused($inputFocused)
        .safeTextInputLocked(editor.creating, isFocused: inputFocused) {
            inputFocused = false
        }
        action("초안 만들기") {
            inputFocused = false
            authority.create(grant)
        }
            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
            .disabled(!authority.canRequest || !grant.settings.canRequestDraft(editor.input))
        action("작성 닫기") {
            inputFocused = false
            authority.close(grant)
        }.buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
    }

    @ViewBuilder
    private func fields(_ draft: PersonalDraftState) -> some View {
        let version = draft.version
        Text("이번만 적용을 누르면 저장한 예문과 이 초안을 AI 모델에 보내요. 답장은 발송하지 않아요. 초안을 직접 고치면 말투를 적용할 수 없어요.")
            .font(.footnote)
        TextField(
            "개인 답장 초안",
            text: Binding(
                get: { authority.editor.state?.body ?? "" },
                set: { authority.edit($0, as: grant, at: version) }
            ),
            axis: .vertical
        )
        .textFieldStyle(.roundedBorder)
        .id(version.source.requestId)
        action("이번만 적용") { authority.apply(grant, at: version) }
            .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
            .disabled(!authority.canRequest || draft.phase != .ready)
        if draft.phase == .pending, let operation = authority.applyOperation {
            action("적용 취소") { authority.cancelApply(operation) }.buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
        }
        if draft.phase == .applied {
            action("되돌리기") { authority.undo(grant, at: version) }.buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
        }
        action("초안 버리고 새로 작성") { authority.discard(grant) }.buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
    }

    private func action(_ title: String, perform: @escaping () -> Void) -> some View {
        Button(action: perform) { Text(title).frame(minHeight: 44) }
    }
}
