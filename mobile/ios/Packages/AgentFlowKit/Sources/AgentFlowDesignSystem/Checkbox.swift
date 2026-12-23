import SwiftUI

public struct SurfaceCheckbox: View {
    static let side: CGFloat = 20
    static let markSize: CGFloat = 12
    static let border: CGFloat = 1.5

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    private let isOn: Bool

    public init(isOn: Bool) {
        self.isOn = isOn
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.checkbox, style: .continuous)
        shape
            .fill(isOn ? palette.action : .clear)
            .overlay(shape.strokeBorder(isOn ? palette.action : palette.fg3, lineWidth: Self.border))
            .overlay {
                if isOn {
                    Image(systemName: "checkmark")
                        .font(.system(size: Self.markSize, weight: .bold))
                        .foregroundStyle(palette.actionInk)
                }
            }
            .frame(width: Self.side, height: Self.side)
            .opacity(isEnabled ? 1 : AgentFlowOpacity.disabled)
            .accessibilityHidden(true)
    }
}

public struct SurfaceCheckboxStyle: ToggleStyle {
    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                SurfaceCheckbox(isOn: configuration.isOn)
                configuration.label
                Spacer(minLength: 0)
            }
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.switch)
        }
    }
}
