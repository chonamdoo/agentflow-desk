import AgentFlowDesignSystem
import SwiftUI

struct NewChatStartLine: View {
    @Environment(\.colorScheme) private var scheme
    let text: String

    var body: some View {
        Text(text)
            .font(AgentFlowFont.xxs)
            .foregroundStyle(AgentFlowPalette.resolved(for: scheme).fg3)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, AgentFlowSpace.u4)
            .accessibilityIdentifier("new-chat-start-line")
    }
}

private struct MaterialAttachWaitsKey: EnvironmentKey {
    static let defaultValue: @MainActor @Sendable (String) -> Bool = { _ in false }
}

extension EnvironmentValues {
    var materialAttachWaits: @MainActor @Sendable (String) -> Bool {
        get { self[MaterialAttachWaitsKey.self] }
        set { self[MaterialAttachWaitsKey.self] = newValue }
    }
}
