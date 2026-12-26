import AgentFlowDesignSystem
import SwiftUI

struct MovedSessionCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let destination: String?
    let open: ((String) -> Void)?

    var body: some View {
        if let destination {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("새 대화에서 이어졌어요")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text("마지막에 보낸 말은 새 대화에서 답하고 있어요. 여기 있던 대화와 쓰던 글은 그대로 남아 있어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                Button("열기") { open?(destination) }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .accessibilityLabel("새 대화 열기")
                    .accessibilityIdentifier("moved-session-open")
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
    }
}
