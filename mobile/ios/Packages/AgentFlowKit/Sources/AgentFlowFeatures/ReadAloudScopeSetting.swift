import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ReadAloudScopeSetting: View {
    @Environment(\.colorScheme) private var colorScheme
    @AppStorage(ReadAloudScope.key) private var scope = ReadAloudScope.summary

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text("읽을 부분").font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                Text("요약만 고르면 긴 답변은 앞 두 문장만 읽어요.").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            AgentFlowSegmentedTabs(
                ReadAloudScope.allCases,
                selected: scope,
                separated: true,
                label: { $0.label },
                identifier: { "read-aloud-scope-\($0.rawValue)" },
                select: { scope = $0 }
            )
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.bottom, AgentFlowSpace.u3)
    }
}
