import SwiftUI

private struct NaraMotionPausedAtKey: EnvironmentKey {
    static let defaultValue: Date? = nil
}

public extension EnvironmentValues {
    var naraMotionPausedAt: Date? {
        get { self[NaraMotionPausedAtKey.self] }
        set { self[NaraMotionPausedAtKey.self] = newValue }
    }
}

public struct NaraProgressMark: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraMotionPausedAt) private var pausedAt

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if pausedAt == nil {
            ProgressView()
                .controlSize(.small)
                .tint(palette.fg2)
        } else {
            Image(systemName: "circle.dotted")
                .font(.system(size: AgentFlowComponentSize.iconMd))
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
        }
    }
}
