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

    public let accent: Color
    public let accentTint: Color
    public let accentTintInk: Color
    public let action: Color
    public let actionInk: Color
    public let userBubbleBg: Color
    public let userBubbleFg: Color
    public let stopBg: Color
    public let stopFg: Color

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
        bg: Color(red: 27.0 / 255.0, green: 26.0 / 255.0, blue: 33.0 / 255.0),
        sunk: Color(red: 20.0 / 255.0, green: 19.0 / 255.0, blue: 26.0 / 255.0),
        s1: Color(red: 39.0 / 255.0, green: 38.0 / 255.0, blue: 47.0 / 255.0),
        s2: Color(red: 43.0 / 255.0, green: 42.0 / 255.0, blue: 53.0 / 255.0),
        s3: Color(red: 52.0 / 255.0, green: 50.0 / 255.0, blue: 63.0 / 255.0),
        fg: Color(red: 246.0 / 255.0, green: 245.0 / 255.0, blue: 250.0 / 255.0),
        fg2: Color(red: 199.0 / 255.0, green: 195.0 / 255.0, blue: 211.0 / 255.0),
        fg3: Color(red: 177.0 / 255.0, green: 173.0 / 255.0, blue: 191.0 / 255.0),
        fg4: Color(red: 151.0 / 255.0, green: 147.0 / 255.0, blue: 166.0 / 255.0),
        hl: Color.white.opacity(0.05),
        hl2: Color.white.opacity(0.09),
        line: Color(red: 57.0 / 255.0, green: 55.0 / 255.0, blue: 65.0 / 255.0),
        line2: Color(red: 69.0 / 255.0, green: 65.0 / 255.0, blue: 80.0 / 255.0),
        ember: Color(red: 239.0 / 255.0, green: 188.0 / 255.0, blue: 134.0 / 255.0),
        emberInk: Color(red: 36.0 / 255.0, green: 25.0 / 255.0, blue: 50.0 / 255.0),
        tileBg: Color(red: 65.0 / 255.0, green: 54.0 / 255.0, blue: 86.0 / 255.0),
        tileFg: Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0),
        accent: Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0),
        accentTint: Color(red: 64.0 / 255.0, green: 51.0 / 255.0, blue: 89.0 / 255.0),
        accentTintInk: Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0),
        action: Color(red: 187.0 / 255.0, green: 154.0 / 255.0, blue: 249.0 / 255.0),
        actionInk: Color(red: 36.0 / 255.0, green: 25.0 / 255.0, blue: 50.0 / 255.0),
        userBubbleBg: Color(red: 72.0 / 255.0, green: 54.0 / 255.0, blue: 101.0 / 255.0),
        userBubbleFg: Color(red: 249.0 / 255.0, green: 245.0 / 255.0, blue: 255.0 / 255.0),
        stopBg: Color(red: 69.0 / 255.0, green: 47.0 / 255.0, blue: 56.0 / 255.0),
        stopFg: Color(red: 255.0 / 255.0, green: 195.0 / 255.0, blue: 190.0 / 255.0),
        running: Color(red: 112.0 / 255.0, green: 207.0 / 255.0, blue: 232.0 / 255.0),
        needs: Color(red: 239.0 / 255.0, green: 188.0 / 255.0, blue: 134.0 / 255.0),
        done: Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0),
        failed: Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0),
        idle: Color(red: 151.0 / 255.0, green: 147.0 / 255.0, blue: 166.0 / 255.0),
        refusal: Color(red: 166.0 / 255.0, green: 202.0 / 255.0, blue: 253.0 / 255.0),
        sealed: Color(red: 201.0 / 255.0, green: 175.0 / 255.0, blue: 255.0 / 255.0),
        human: Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0),
        merged: Color(red: 212.0 / 255.0, green: 186.0 / 255.0, blue: 250.0 / 255.0),
        taint: Color(red: 242.0 / 255.0, green: 155.0 / 255.0, blue: 224.0 / 255.0),
        diffAdd: Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0),
        diffDel: Color(red: 255.0 / 255.0, green: 139.0 / 255.0, blue: 144.0 / 255.0),
        ring: Color(red: 170.0 / 255.0, green: 136.0 / 255.0, blue: 242.0 / 255.0),
        agents: [
            Color(red: 101.0 / 255.0, green: 204.0 / 255.0, blue: 223.0 / 255.0),
            Color(red: 197.0 / 255.0, green: 162.0 / 255.0, blue: 255.0 / 255.0),
            Color(red: 245.0 / 255.0, green: 184.0 / 255.0, blue: 117.0 / 255.0),
            Color(red: 255.0 / 255.0, green: 159.0 / 255.0, blue: 186.0 / 255.0),
            Color(red: 148.0 / 255.0, green: 173.0 / 255.0, blue: 255.0 / 255.0),
            Color(red: 109.0 / 255.0, green: 212.0 / 255.0, blue: 160.0 / 255.0),
            Color(red: 212.0 / 255.0, green: 186.0 / 255.0, blue: 250.0 / 255.0)
        ]
    )

    public static let light = AgentFlowPalette(
        bg: Color(red: 245.0 / 255.0, green: 244.0 / 255.0, blue: 250.0 / 255.0),
        sunk: Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0),
        s1: Color.white,
        s2: Color(red: 247.0 / 255.0, green: 246.0 / 255.0, blue: 252.0 / 255.0),
        s3: Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0),
        fg: Color(red: 35.0 / 255.0, green: 30.0 / 255.0, blue: 48.0 / 255.0),
        fg2: Color(red: 53.0 / 255.0, green: 48.0 / 255.0, blue: 68.0 / 255.0),
        fg3: Color(red: 95.0 / 255.0, green: 90.0 / 255.0, blue: 112.0 / 255.0),
        fg4: Color(red: 112.0 / 255.0, green: 108.0 / 255.0, blue: 128.0 / 255.0),
        hl: Color.white.opacity(0.90),
        hl2: Color.white,
        line: Color(red: 222.0 / 255.0, green: 219.0 / 255.0, blue: 233.0 / 255.0),
        line2: Color(red: 207.0 / 255.0, green: 203.0 / 255.0, blue: 222.0 / 255.0),
        ember: Color(red: 154.0 / 255.0, green: 83.0 / 255.0, blue: 17.0 / 255.0),
        emberInk: Color.white,
        tileBg: Color(red: 237.0 / 255.0, green: 234.0 / 255.0, blue: 246.0 / 255.0),
        tileFg: Color(red: 83.0 / 255.0, green: 61.0 / 255.0, blue: 133.0 / 255.0),
        accent: Color(red: 105.0 / 255.0, green: 69.0 / 255.0, blue: 170.0 / 255.0),
        accentTint: Color(red: 226.0 / 255.0, green: 214.0 / 255.0, blue: 252.0 / 255.0),
        accentTintInk: Color(red: 76.0 / 255.0, green: 46.0 / 255.0, blue: 134.0 / 255.0),
        action: Color(red: 103.0 / 255.0, green: 69.0 / 255.0, blue: 191.0 / 255.0),
        actionInk: Color.white,
        userBubbleBg: Color(red: 72.0 / 255.0, green: 54.0 / 255.0, blue: 101.0 / 255.0),
        userBubbleFg: Color.white,
        stopBg: Color(red: 246.0 / 255.0, green: 226.0 / 255.0, blue: 228.0 / 255.0),
        stopFg: Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0),
        running: Color(red: 0.0 / 255.0, green: 98.0 / 255.0, blue: 168.0 / 255.0),
        needs: Color(red: 129.0 / 255.0, green: 71.0 / 255.0, blue: 18.0 / 255.0),
        done: Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0),
        failed: Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0),
        idle: Color(red: 95.0 / 255.0, green: 90.0 / 255.0, blue: 112.0 / 255.0),
        refusal: Color(red: 61.0 / 255.0, green: 82.0 / 255.0, blue: 107.0 / 255.0),
        sealed: Color(red: 83.0 / 255.0, green: 61.0 / 255.0, blue: 133.0 / 255.0),
        human: Color(red: 0.0 / 255.0, green: 104.0 / 255.0, blue: 133.0 / 255.0),
        merged: Color(red: 93.0 / 255.0, green: 56.0 / 255.0, blue: 158.0 / 255.0),
        taint: Color(red: 155.0 / 255.0, green: 31.0 / 255.0, blue: 108.0 / 255.0),
        diffAdd: Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0),
        diffDel: Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0),
        ring: Color(red: 105.0 / 255.0, green: 69.0 / 255.0, blue: 170.0 / 255.0),
        agents: [
            Color(red: 0.0 / 255.0, green: 118.0 / 255.0, blue: 143.0 / 255.0),
            Color(red: 111.0 / 255.0, green: 73.0 / 255.0, blue: 181.0 / 255.0),
            Color(red: 154.0 / 255.0, green: 90.0 / 255.0, blue: 16.0 / 255.0),
            Color(red: 173.0 / 255.0, green: 59.0 / 255.0, blue: 103.0 / 255.0),
            Color(red: 55.0 / 255.0, green: 91.0 / 255.0, blue: 181.0 / 255.0),
            Color(red: 13.0 / 255.0, green: 110.0 / 255.0, blue: 59.0 / 255.0),
            Color(red: 105.0 / 255.0, green: 69.0 / 255.0, blue: 170.0 / 255.0)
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
    public static let xs: CGFloat = 8
    public static let sm: CGFloat = 10
    public static let md: CGFloat = 15
    public static let lg: CGFloat = 18
    public static let xl: CGFloat = 20
    public static let xl2: CGFloat = 28
    public static let pill: CGFloat = 999
}

public enum AgentFlowFont {
    public static let hero = Font.system(size: 34, weight: .bold)
    public static let display = Font.system(size: 28, weight: .bold)
    public static let h2 = Font.system(size: 20, weight: .bold)
    public static let title = Font.system(size: 16, weight: .semibold)
    public static let body = Font.system(size: 16, weight: .regular)
    public static let ui = Font.system(size: 15, weight: .medium)
    public static let xxs = Font.system(size: 13, weight: .medium)
    public static let xxxs = Font.system(size: 12, weight: .semibold)
    public static let mono = Font.system(size: 13, weight: .regular, design: .monospaced)
    public static let monoSmall = Font.system(size: 12, weight: .medium, design: .monospaced)
    public static let monoXxs = Font.system(size: 11, weight: .semibold, design: .monospaced)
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
    public static let tabBarBottomPadding: CGFloat = 14
    public static let tabBarHorizontalMargin: CGFloat = 14
    public static let screenHorizontalPadding: CGFloat = 20
    public static let headerMinHeight: CGFloat = 74
    public static let headerHorizontalPadding: CGFloat = 18
    public static let headerVerticalPadding: CGFloat = 12
    public static let controlMinHeight: CGFloat = 48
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

    public static func disabledContrastColors(
        for palette: AgentFlowPalette
    ) -> (foreground: Color, background: Color, border: Color) {
        (palette.fg3, palette.s3, palette.line2)
    }

    public func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shadowColor = AgentFlowElevation.lift1.shadowColor(isDark: colorScheme == .dark)
        let disabledColors = Self.disabledContrastColors(for: palette)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(isEnabled ? palette.actionInk : disabledColors.foreground)
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight)
            .background(
                Group {
                    if isEnabled {
                        shape.fill(
                            palette.action
                                .opacity(configuration.isPressed ? 0.88 : 1.0)
                                .shadow(.drop(color: shadowColor, radius: 2, x: 0, y: 1))
                        )
                    } else {
                        shape
                            .fill(disabledColors.background)
                            .overlay(shape.strokeBorder(disabledColors.border, lineWidth: 1))
                    }
                }
            )
            .scaleEffect(configuration.isPressed && isEnabled && !reduceMotion ? AgentFlowMotion.pressScale : 1.0)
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
        let isDark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        let shadowColor = AgentFlowElevation.lift1.shadowColor(isDark: isDark)
        let surfaceFill = isDark
            ? (configuration.isPressed ? palette.s2 : palette.s3)
            : (configuration.isPressed ? palette.s2 : palette.s1)
        configuration.label
            .font(AgentFlowFont.ui.weight(.semibold))
            .foregroundStyle(palette.fg)
            .padding(.horizontal, 15)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight)
            .background(
                shape.fill(
                    surfaceFill
                        .shadow(.drop(color: shadowColor, radius: 2, x: 0, y: 1))
                )
            )
            .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: configuration.isPressed ? palette.hl2 : palette.hl))
            .overlay(shape.strokeBorder(palette.line, lineWidth: 1))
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
            .foregroundStyle(palette.stopFg)
            .padding(.horizontal, 15)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.controlMinHeight)
            .background(
                ZStack {
                    shape.fill(palette.stopBg)
                    if configuration.isPressed {
                        shape.fill(Color.black.opacity(colorScheme == .dark ? 0.16 : 0.06))
                    }
                }
            )
            .overlay(shape.strokeBorder(palette.failed.opacity(0.32), lineWidth: 1))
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
