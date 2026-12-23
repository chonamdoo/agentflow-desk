import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct RunActionsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let actions: [RunAction]
    let state: EvidenceState
    let blockedReason: String?
    let onAct: (RunAction, RunActionAnswer) -> Void

    private var ready: Bool { blockedReason == nil && state.pendingActionIndex == nil && !state.isLoading }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if let error = state.actionError {
            RefusalNoticeBanner(title: "실행하지 못했습니다", detail: error)
        }
        ForEach(actions) { action in
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let question = action.question {
                    Text(question).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                }
                if !action.isSendable {
                    ResultButton(title: action.label, phase: .idle) {}
                        .disabled(true)
                    Text("이 앱이 모르는 조치라 보낼 수 없어요. 앱과 컴퓨터를 최신 버전으로 맞춰 주세요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else if action.takesText {
                    RunTextAnswer(action: action, ready: ready) { onAct(action, RunActionAnswer(text: $0)) }
                        .id(action.actionKey)
                } else if action.isDecision {
                    ForEach(action.choices, id: \.choiceKey) { choice in
                        Button { onAct(action, RunActionAnswer(choice: choice)) } label: {
                            Text(choice.label).frame(maxWidth: .infinity)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!ready)
                    }
                } else {
                    ResultButton(
                        title: action.label,
                        phase: state.pendingActionIndex == action.index ? .working("요청 중") : .idle
                    ) { onAct(action, RunActionAnswer()) }
                        .disabled(!ready)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("run-action-\(action.index)")
        }
        if !actions.isEmpty {
            Text(blockedReason ?? "서버에 등록된 작업 명령을 실행하고 결과를 확인합니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
        }
    }
}

private struct RunTextAnswer: View {
    let action: RunAction
    let ready: Bool
    let onSend: (String) -> Void
    @State private var text = ""

    private var isBlank: Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        TextField("답변 입력", text: $text, axis: .vertical)
            .lineLimit(1...5)
            .textFieldStyle(.roundedBorder)
            .disabled(!ready)
            .accessibilityIdentifier("run-action-text-\(action.index)")
        ResultButton(title: "답변 보내기", phase: .idle) { onSend(text) }
            .disabled(!ready || isBlank)
    }
}
