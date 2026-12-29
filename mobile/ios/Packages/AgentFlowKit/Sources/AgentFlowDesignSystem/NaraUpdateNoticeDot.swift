import SwiftUI

public struct NaraUpdateNoticeDot: View {
    @Environment(\.colorScheme) private var colorScheme
    private let label: String
    private let identifier: String

    public init(label: String, identifier: String = "update-notice-dot") {
        self.label = label
        self.identifier = identifier
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Circle()
            .fill(palette.amb)
            .frame(width: AgentFlowSpace.u1_5, height: AgentFlowSpace.u1_5)
            .accessibilityLabel(label)
            .accessibilityIdentifier(identifier)
    }
}
