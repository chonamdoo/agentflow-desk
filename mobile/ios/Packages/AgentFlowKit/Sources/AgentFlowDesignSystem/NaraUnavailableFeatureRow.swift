import SwiftUI

public struct NaraUnavailableFeatureRow: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let reason: String
    private let systemImage: String?

    public init(
        title: String,
        reason: String,
        systemImage: String? = nil
    ) {
        self.title = title
        self.reason = reason
        self.systemImage = systemImage
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            if let systemImage {
                Image(systemName: systemImage)
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg4)
                    .frame(width: AgentFlowComponentSize.iconMd, height: AgentFlowComponentSize.iconMd)
                    .padding(.top, AgentFlowSpace.u0_5)
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(verbatim: title)
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Text(verbatim: reason)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
        .background(shape.fill(palette.s2))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .allowsHitTesting(false)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isStaticText)
        .accessibilityLabel("\(title), 사용할 수 없음, \(reason)")
    }
}
