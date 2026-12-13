import AgentFlowDomain
import SwiftUI

public struct AgentFlowPalette: Sendable {
    public let bg: Color
    public let sunk: Color
    public let s1: Color
    public let s2: Color
    public let s3: Color

    public let fg: Color
    public let fg2: Color
    public let fg3: Color
    public let fg4: Color

    public let hl: Color
    public let hl2: Color
    public let line: Color
    public let line2: Color

    public let ember: Color
    public let emberInk: Color
    public let tileBg: Color
    public let tileFg: Color

    public let running: Color
    public let needs: Color
    public let done: Color
    public let failed: Color
    public let idle: Color
    public let refusal: Color
    public let sealed: Color
    public let human: Color
    public let merged: Color
    public let taint: Color
    public let diffAdd: Color
    public let diffDel: Color
    public let ring: Color

    public let agents: [Color]

    public var action: Color { fg }
    public var actionInk: Color { bg }

    public func color(for tone: StatusTone) -> Color {
        switch tone {
        case .running: return running
        case .needs: return needs
        case .done: return done
        case .failed: return failed
        case .idle: return idle
        case .refusal: return refusal
        case .sealed: return sealed
        case .human: return human
        case .merged: return merged
        case .taint: return taint
        }
    }

    public func agentColor(index: Int) -> Color {
        let clamped = max(1, min(index, agents.count))
        return agents[clamped - 1]
    }

    /// Status text colour that preserves WCAG >= 4.5:1 contrast against the 15%-tinted pill over `s1`.
    public func badgeTextColor(for tone: StatusTone, isDark: Bool) -> Color {
        if isDark {
            return tone == .idle ? fg2 : color(for: tone)
        }
        switch tone {
        case .refusal, .sealed, .merged, .taint:
            return color(for: tone)
        case .running, .needs, .done, .failed, .idle, .human:
            return fg2
        }
    }

    public static let dark = AgentFlowPalette(
        bg: Color(red: 0.0282, green: 0.0369, blue: 0.0588),
        sunk: Color(red: 0.0156, green: 0.0211, blue: 0.0372),
        s1: Color(red: 0.0541, green: 0.0653, blue: 0.0902),
        s2: Color(red: 0.0842, green: 0.0968, blue: 0.1249),
        s3: Color(red: 0.1157, green: 0.1298, blue: 0.1609),
        fg: Color(red: 0.9453, green: 0.9504, blue: 0.9614),
        fg2: Color(red: 0.7305, green: 0.7438, blue: 0.7726),
        fg3: Color(red: 0.5512, green: 0.5673, blue: 0.6022),
        fg4: Color(red: 0.3963, green: 0.4114, blue: 0.4443),
        hl: Color.white.opacity(0.07),
        hl2: Color.white.opacity(0.10),
        line: Color.white.opacity(0.06),
        line2: Color.white.opacity(0.11),
        ember: Color(red: 1.0000, green: 0.6667, blue: 0.2392),
        emberInk: Color(red: 0.1490, green: 0.0671, blue: 0.0066),
        tileBg: Color(red: 0.0431, green: 0.0510, blue: 0.0706),
        tileFg: Color(red: 0.9608, green: 0.6627, blue: 0.2353),
        running: Color(red: 0.2358, green: 0.6984, blue: 0.9761),
        needs: Color(red: 0.9842, green: 0.6803, blue: 0.2098),
        done: Color(red: 0.2635, green: 0.8007, blue: 0.5291),
        failed: Color(red: 0.9932, green: 0.3476, blue: 0.3722),
        idle: Color(red: 0.4412, green: 0.4566, blue: 0.4902),
        refusal: Color(red: 0.5366, green: 0.6390, blue: 0.7472),
        sealed: Color(red: 0.5550, green: 0.5895, blue: 1.0000),
        human: Color(red: 0.0000, green: 0.7527, blue: 0.8702),
        merged: Color(red: 0.7412, green: 0.5869, blue: 0.9632),
        taint: Color(red: 0.8851, green: 0.4510, blue: 0.8325),
        diffAdd: Color(red: 0.3320, green: 0.7958, blue: 0.4900),
        diffDel: Color(red: 0.9972, green: 0.4057, blue: 0.3959),
        ring: Color(red: 0.8459, green: 0.8708, blue: 0.9247),
        agents: [
            Color(red: 0.6028, green: 0.7164, blue: 0.9606),
            Color(red: 0.4084, green: 0.7805, blue: 0.8679),
            Color(red: 0.8564, green: 0.6331, blue: 0.8333),
            Color(red: 0.7548, green: 0.6659, blue: 0.9239),
            Color(red: 0.9339, green: 0.6231, blue: 0.6204),
            Color(red: 0.5681, green: 0.7838, blue: 0.5718),
            Color(red: 0.8287, green: 0.7018, blue: 0.4330)
        ]
    )

    public static let light = AgentFlowPalette(
        bg: Color(red: 0.9816, green: 0.9844, blue: 0.9899),
        sunk: Color(red: 0.9397, green: 0.9453, blue: 0.9561),
        s1: Color.white,
        s2: Color(red: 0.9645, green: 0.9687, blue: 0.9769),
        s3: Color.white,
        fg: Color(red: 0.0693, green: 0.0821, blue: 0.1073),
        fg2: Color(red: 0.2391, green: 0.2554, blue: 0.2873),
        fg3: Color(red: 0.3885, green: 0.4063, blue: 0.4409),
        fg4: Color(red: 0.5161, green: 0.5323, blue: 0.5638),
        hl: Color.white.opacity(0.90),
        hl2: Color.white,
        line: Color(red: 0.0737, green: 0.0865, blue: 0.1119).opacity(0.09),
        line2: Color(red: 0.0737, green: 0.0865, blue: 0.1119).opacity(0.17),
        ember: Color(red: 0.8540, green: 0.4392, blue: 0.0000),
        emberInk: Color(red: 1.0000, green: 0.9847, blue: 0.9528),
        tileBg: Color(red: 0.0431, green: 0.0510, blue: 0.0706),
        tileFg: Color(red: 0.9608, green: 0.6627, blue: 0.2353),
        running: Color(red: 0.0000, green: 0.4287, blue: 0.7424),
        needs: Color(red: 0.6964, green: 0.3834, blue: 0.0000),
        done: Color(red: 0.0000, green: 0.4990, blue: 0.2620),
        failed: Color(red: 0.8165, green: 0.1140, blue: 0.1303),
        idle: Color(red: 0.4402, green: 0.4571, blue: 0.4901),
        refusal: Color(red: 0.3038, green: 0.3988, blue: 0.4983),
        sealed: Color(red: 0.3026, green: 0.2793, blue: 0.8054),
        human: Color(red: 0.0000, green: 0.4651, blue: 0.6034),
        merged: Color(red: 0.4546, green: 0.2675, blue: 0.7044),
        taint: Color(red: 0.6911, green: 0.1502, blue: 0.4853),
        diffAdd: Color(red: 0.0000, green: 0.4669, blue: 0.2127),
        diffDel: Color(red: 0.7589, green: 0.1497, blue: 0.1871),
        ring: Color(red: 0.1495, green: 0.1796, blue: 0.2398),
        agents: [
            Color(red: 0.3084, green: 0.4328, blue: 0.7192),
            Color(red: 0.0000, green: 0.5090, blue: 0.6153),
            Color(red: 0.5957, green: 0.3347, blue: 0.5749),
            Color(red: 0.4893, green: 0.3743, blue: 0.6773),
            Color(red: 0.6764, green: 0.3179, blue: 0.3286),
            Color(red: 0.2438, green: 0.5154, blue: 0.2617),
            Color(red: 0.5702, green: 0.4175, blue: 0.0000)
        ]
    )

    public static func resolved(for colorScheme: ColorScheme) -> AgentFlowPalette {
        colorScheme == .dark ? .dark : .light
    }
}

public enum AgentFlowSpace {
    public static let u0_5: CGFloat = GeneratedAgentFlowSpace.u0_5
    public static let u1: CGFloat = GeneratedAgentFlowSpace.u1
    public static let u1_5: CGFloat = GeneratedAgentFlowSpace.u1_5
    public static let u2: CGFloat = GeneratedAgentFlowSpace.u2
    public static let u2_5: CGFloat = GeneratedAgentFlowSpace.u2_5
    public static let u3: CGFloat = GeneratedAgentFlowSpace.u3
    public static let u3_5: CGFloat = GeneratedAgentFlowSpace.u3_5
    public static let u4: CGFloat = GeneratedAgentFlowSpace.u4
    public static let u5: CGFloat = GeneratedAgentFlowSpace.u5
    public static let u6: CGFloat = GeneratedAgentFlowSpace.u6
    public static let u7: CGFloat = GeneratedAgentFlowSpace.u7
    public static let u8: CGFloat = GeneratedAgentFlowSpace.u8
    public static let u9: CGFloat = GeneratedAgentFlowSpace.u9
}

public enum AgentFlowRadius {
    public static let xs: CGFloat = 5
    public static let sm: CGFloat = 7
    public static let md: CGFloat = 9
    public static let lg: CGFloat = 12
    public static let xl: CGFloat = 16
    public static let xl2: CGFloat = 22
    public static let pill: CGFloat = 999
}

public enum AgentFlowFont {
    public static let hero = Font.system(size: 40, weight: .bold)
    public static let display = Font.system(size: 27, weight: .bold)
    public static let h2 = Font.system(size: 19, weight: .semibold)
    public static let title = Font.system(size: 15.5, weight: .semibold)
    public static let body = Font.system(size: 14, weight: .regular)
    public static let ui = Font.system(size: 12.5, weight: .medium)
    public static let xxs = Font.system(size: 11, weight: .medium)
    public static let xxxs = Font.system(size: 10, weight: .semibold)
    public static let mono = Font.system(size: 12, weight: .regular, design: .monospaced)
    public static let monoSmall = Font.system(size: 11, weight: .medium, design: .monospaced)
    public static let monoXxs = Font.system(size: 10, weight: .semibold, design: .monospaced)
}

public enum AgentFlowDuration {
    public static let d1: TimeInterval = 0.12
    public static let d2: TimeInterval = 0.18
    public static let d3: TimeInterval = 0.26
    public static let d4: TimeInterval = 0.42
}

public enum AgentFlowLayout {
    /// Additive bottom clearance inside vertical ScrollViews so bottom cards, buttons, and captions never clip
    /// behind the translucent tab bar or home indicator across iPhone sizes and Dynamic Type scales.
    public static let scrollBottomClearance: CGFloat = 44
    /// Additive bottom clearance inside modal sheet ScrollViews above the home indicator or sticky sheet footer.
    public static let sheetBottomClearance: CGFloat = 36
    public static let tabBarTopPadding: CGFloat = 8
    public static let tabBarBottomPadding: CGFloat = 8
}

public enum AgentFlowMotion {
    public static let spring = Animation.spring(response: 0.28, dampingFraction: 0.78)
    public static let quickSpring = Animation.spring(response: 0.20, dampingFraction: 0.80)
    public static let pressScale: CGFloat = 0.985
    public static let pillPressScale: CGFloat = 0.96
}

public enum AgentFlowElevation: Sendable {
    case flat
    case lift1
    case lift2
    case lift3

    public func shadowRadius(isDark: Bool) -> CGFloat {
        switch self {
        case .flat: return 0
        case .lift1: return 2
        case .lift2: return isDark ? 12 : 10
        case .lift3: return isDark ? 24 : 20
        }
    }

    public func shadowY() -> CGFloat {
        switch self {
        case .flat: return 0
        case .lift1: return 1
        case .lift2: return 6
        case .lift3: return 14
        }
    }

    public func shadowColor(isDark: Bool) -> Color {
        let lightShadowTint = Color(red: 0.0737, green: 0.0865, blue: 0.1119)
        switch self {
        case .flat:
            return .clear
        case .lift1:
            return isDark ? Color.black.opacity(0.34) : lightShadowTint.opacity(0.07)
        case .lift2:
            return isDark ? Color.black.opacity(0.52) : lightShadowTint.opacity(0.13)
        case .lift3:
            return isDark ? Color.black.opacity(0.68) : lightShadowTint.opacity(0.18)
        }
    }

    public func highlightColor(in palette: AgentFlowPalette, isDark: Bool = true) -> Color? {
        switch self {
        case .flat: return nil
        case .lift1: return palette.hl
        case .lift2, .lift3: return isDark ? palette.hl2 : palette.hl
        }
    }

    public func borderColor(in palette: AgentFlowPalette) -> Color {
        switch self {
        case .flat, .lift1: return palette.line
        case .lift2, .lift3: return palette.line2
        }
    }
}

public struct TactileCardButtonStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pressScale : 1.0)
            .opacity(configuration.isPressed ? 0.96 : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct TactilePillButtonStyle: ButtonStyle {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pillPressScale : 1.0)
            .opacity(configuration.isPressed ? 0.92 : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct AchromaticPrimaryButtonStyle: ButtonStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shadowColor = AgentFlowElevation.lift1.shadowColor(isDark: colorScheme == .dark)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(palette.actionInk)
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, 10)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(
                        palette.action
                            .opacity(isEnabled ? (configuration.isPressed ? 0.88 : 1.0) : 0.36)
                            .shadow(.drop(color: shadowColor, radius: 2, x: 0, y: 1))
                    )
            )
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pressScale : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct SurfaceSecondaryButtonStyle: ButtonStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let shadowColor = AgentFlowElevation.lift1.shadowColor(isDark: colorScheme == .dark)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(palette.fg)
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, 9)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(
                shape.fill(
                    (configuration.isPressed ? palette.s3 : palette.s2)
                        .shadow(.drop(color: shadowColor, radius: 2, x: 0, y: 1))
                )
            )
            .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: configuration.isPressed ? palette.hl2 : palette.hl))
            .overlay(shape.strokeBorder(palette.line2, lineWidth: 1))
            .opacity(isEnabled ? 1.0 : 0.36)
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pressScale : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct DangerButtonStyle: ButtonStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(palette.failed)
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, 9)
            .frame(maxWidth: .infinity, minHeight: 44)
            .background(shape.fill(palette.failed.opacity(configuration.isPressed ? 0.22 : 0.14)))
            .overlay(shape.strokeBorder(palette.failed.opacity(0.38), lineWidth: 1))
            .opacity(isEnabled ? 1.0 : 0.36)
            .scaleEffect(configuration.isPressed && !reduceMotion ? AgentFlowMotion.pressScale : 1.0)
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isPressed)
    }
}

public struct TopHighlightOverlay: View {
    private let cornerRadius: CGFloat
    private let color: Color

    public init(cornerRadius: CGFloat, color: Color) {
        self.cornerRadius = cornerRadius
        self.color = color
    }

    public var body: some View {
        RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
            .strokeBorder(
                LinearGradient(
                    stops: [
                        .init(color: color, location: 0.0),
                        .init(color: color.opacity(0.65), location: 0.06),
                        .init(color: color.opacity(0), location: 0.22),
                        .init(color: .clear, location: 1.0)
                    ],
                    startPoint: .top,
                    endPoint: .bottom
                ),
                lineWidth: 1
            )
            .allowsHitTesting(false)
    }
}

public struct SurfaceCardModifier: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    private let elevation: AgentFlowElevation
    private let cornerRadius: CGFloat
    private let borderColor: Color?
    private let tintColor: Color?

    public init(
        elevated: Bool = true,
        cornerRadius: CGFloat = AgentFlowRadius.xl,
        elevation: AgentFlowElevation? = nil,
        borderColor: Color? = nil,
        tintColor: Color? = nil
    ) {
        self.elevation = elevation ?? (elevated ? .lift1 : .flat)
        self.cornerRadius = cornerRadius
        self.borderColor = borderColor
        self.tintColor = tintColor
    }

    public func body(content: Content) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
        let shadowColor = elevation.shadowColor(isDark: isDark)
        let shadowRadius = elevation.shadowRadius(isDark: isDark)
        let shadowY = elevation.shadowY()
        content
            .background(
                ZStack {
                    shape.fill(
                        palette.s1.shadow(.drop(color: shadowColor, radius: shadowRadius, x: 0, y: shadowY))
                    )
                    if let tintColor {
                        shape.fill(tintColor)
                    }
                }
            )
            .overlay {
                if let highlight = elevation.highlightColor(in: palette, isDark: isDark) {
                    TopHighlightOverlay(cornerRadius: cornerRadius, color: highlight)
                }
            }
            .overlay(shape.strokeBorder(borderColor ?? elevation.borderColor(in: palette), lineWidth: 1))
    }
}

/// Wrapping horizontal layout matching `ds.css` `.cluster` so status pills and tags wrap cleanly on narrow screens.
public struct AgentFlowWrapLayout: Layout {
    public var spacing: CGFloat

    public init(spacing: CGFloat = 7) {
        self.spacing = spacing
    }

    public func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width ?? 320, subviews: subviews).size
    }

    public func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let result = arrange(width: bounds.width, subviews: subviews)
        for index in subviews.indices {
            let origin = result.origins[index]
            subviews[index].place(
                at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y),
                proposal: result.proposals[index]
            )
        }
    }

    private func arrange(width: CGFloat, subviews: Subviews) -> (size: CGSize, origins: [CGPoint], proposals: [ProposedViewSize]) {
        let maxWidth = width.isFinite && width > 0 ? width : nil
        var origins: [CGPoint] = []
        var proposals: [ProposedViewSize] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var rowHeight: CGFloat = 0
        var maxX: CGFloat = 0
        for view in subviews {
            let intrinsic = view.sizeThatFits(.unspecified)
            let itemProposal: ProposedViewSize
            let size: CGSize
            if let maxWidth, intrinsic.width > maxWidth {
                itemProposal = ProposedViewSize(width: maxWidth, height: nil)
                size = view.sizeThatFits(itemProposal)
            } else {
                itemProposal = .unspecified
                size = intrinsic
            }
            if x > 0, let maxWidth, x + size.width > maxWidth {
                x = 0
                y += rowHeight + spacing
                rowHeight = 0
            }
            origins.append(CGPoint(x: x, y: y))
            proposals.append(itemProposal)
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
            maxX = max(maxX, x - spacing)
        }
        return (CGSize(width: maxX, height: y + rowHeight), origins, proposals)
    }
}

public extension View {
    func agentFlowCard(
        elevated: Bool = true,
        cornerRadius: CGFloat = AgentFlowRadius.xl,
        elevation: AgentFlowElevation? = nil,
        borderColor: Color? = nil,
        tintColor: Color? = nil
    ) -> some View {
        modifier(
            SurfaceCardModifier(
                elevated: elevated,
                cornerRadius: cornerRadius,
                elevation: elevation,
                borderColor: borderColor,
                tintColor: tintColor
            )
        )
    }
}
