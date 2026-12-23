import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

private extension Color {
    init(shellRGBA bytes: (UInt8, UInt8, UInt8, UInt8)) {
        self.init(red: Double(bytes.0) / 255, green: Double(bytes.1) / 255, blue: Double(bytes.2) / 255, opacity: Double(bytes.3) / 255)
    }
}

public struct ComposerVoicePalette: Sendable {
    public let fg: Color
    public let sub: Color
    public let chip: Color
    public let panel: Color
    public let line: Color
    public let shadow = Color(shellRGBA: (21, 40, 75, 10))
    public let chipRadius: CGFloat = 12
    public var wave: Color { sub.opacity(0.82) }

    public init(scheme: ColorScheme) {
        let dark = scheme == .dark
        fg = Color(shellRGBA: dark ? (242, 245, 251, 255) : (23, 36, 62, 255))
        sub = Color(shellRGBA: dark ? (173, 186, 209, 255) : (88, 104, 128, 255))
        chip = Color(shellRGBA: dark ? (52, 59, 74, 255) : (237, 241, 247, 255))
        panel = dark ? Color(shellRGBA: (36, 43, 55, 255)) : .white
        line = Color(shellRGBA: dark ? (69, 81, 103, 255) : (204, 214, 230, 255))
    }
}

public struct AgentFlowPalette: Sendable {
    public let bg: Color
    public let sunk: Color
    public let drawerSurface: Color
    public let homeCanvas: Color
    public let mintSoft: Color
    public let mintInk: Color
    public let quietInk: Color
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

    public var composerColors: (surface: Color, stoppingFill: Color, stoppingInk: Color) {
        (s1, s3, fg)
    }

    public func fieldBorder(focused: Bool) -> Color {
        focused ? ring : line2
    }

    public func selectionMark(selected: Bool) -> Color {
        selected ? ring : fg4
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
        bg: GeneratedAgentFlowDarkColors.bg,
        sunk: GeneratedAgentFlowDarkColors.sunk,
        drawerSurface: Color(shellRGBA: GeneratedAgentFlowShell.darkDrawer),
        homeCanvas: Color(shellRGBA: GeneratedAgentFlowShell.darkCanvas),
        mintSoft: Color(shellRGBA: GeneratedAgentFlowShell.darkMintSoft),
        mintInk: Color(shellRGBA: GeneratedAgentFlowShell.darkMintInk),
        quietInk: Color(shellRGBA: GeneratedAgentFlowShell.darkQuietInk),
        s1: GeneratedAgentFlowDarkColors.s1,
        s2: GeneratedAgentFlowDarkColors.s2,
        s3: GeneratedAgentFlowDarkColors.s3,
        fg: GeneratedAgentFlowDarkColors.fg,
        fg2: GeneratedAgentFlowDarkColors.fg2,
        fg3: GeneratedAgentFlowDarkColors.fg3,
        fg4: GeneratedAgentFlowDarkColors.fg4,
        hl: GeneratedAgentFlowDarkColors.hl,
        hl2: GeneratedAgentFlowDarkColors.hl2,
        line: GeneratedAgentFlowDarkColors.line,
        line2: GeneratedAgentFlowDarkColors.line2,
        ember: GeneratedAgentFlowDarkColors.ember,
        emberInk: GeneratedAgentFlowDarkColors.emberInk,
        tileBg: GeneratedAgentFlowDarkColors.tileBg,
        tileFg: GeneratedAgentFlowDarkColors.tileFg,
        accent: Color(red: 149.0 / 255.0, green: 188.0 / 255.0, blue: 255.0 / 255.0),
        accentTint: GeneratedAgentFlowDarkColors.tileBg,
        accentTintInk: Color(red: 164.0 / 255.0, green: 200.0 / 255.0, blue: 255.0 / 255.0),
        action: GeneratedAgentFlowDarkColors.action,
        actionInk: GeneratedAgentFlowDarkColors.actionInk,
        userBubbleBg: GeneratedAgentFlowDarkColors.s2,
        userBubbleFg: GeneratedAgentFlowDarkColors.fg,
        stopBg: Color(red: 69.0 / 255.0, green: 47.0 / 255.0, blue: 56.0 / 255.0),
        stopFg: Color(red: 255.0 / 255.0, green: 195.0 / 255.0, blue: 190.0 / 255.0),
        running: GeneratedAgentFlowDarkColors.running,
        needs: GeneratedAgentFlowDarkColors.needs,
        done: GeneratedAgentFlowDarkColors.done,
        failed: GeneratedAgentFlowDarkColors.failed,
        idle: GeneratedAgentFlowDarkColors.idle,
        refusal: GeneratedAgentFlowDarkColors.refusal,
        sealed: GeneratedAgentFlowDarkColors.sealed,
        human: GeneratedAgentFlowDarkColors.human,
        merged: GeneratedAgentFlowDarkColors.merged,
        taint: GeneratedAgentFlowDarkColors.taint,
        diffAdd: GeneratedAgentFlowDarkColors.diffAdd,
        diffDel: GeneratedAgentFlowDarkColors.diffDel,
        ring: GeneratedAgentFlowDarkColors.ring,
        agents: [
            GeneratedAgentFlowDarkColors.agent1,
            GeneratedAgentFlowDarkColors.agent2,
            GeneratedAgentFlowDarkColors.agent3,
            GeneratedAgentFlowDarkColors.agent4,
            GeneratedAgentFlowDarkColors.agent5,
            GeneratedAgentFlowDarkColors.agent6,
            GeneratedAgentFlowDarkColors.agent7
        ]
    )

    public static let light = AgentFlowPalette(
        bg: GeneratedAgentFlowLightColors.bg,
        sunk: GeneratedAgentFlowLightColors.sunk,
        drawerSurface: Color(shellRGBA: GeneratedAgentFlowShell.lightDrawer),
        homeCanvas: Color(shellRGBA: GeneratedAgentFlowShell.lightCanvas),
        mintSoft: Color(shellRGBA: GeneratedAgentFlowShell.lightMintSoft),
        mintInk: Color(shellRGBA: GeneratedAgentFlowShell.lightMintInk),
        quietInk: Color(shellRGBA: GeneratedAgentFlowShell.lightQuietInk),
        s1: GeneratedAgentFlowLightColors.s1,
        s2: GeneratedAgentFlowLightColors.s2,
        s3: GeneratedAgentFlowLightColors.s3,
        fg: GeneratedAgentFlowLightColors.fg,
        fg2: GeneratedAgentFlowLightColors.fg2,
        fg3: GeneratedAgentFlowLightColors.fg3,
        fg4: GeneratedAgentFlowLightColors.fg4,
        hl: GeneratedAgentFlowLightColors.hl,
        hl2: GeneratedAgentFlowLightColors.hl2,
        line: GeneratedAgentFlowLightColors.line,
        line2: GeneratedAgentFlowLightColors.line2,
        ember: GeneratedAgentFlowLightColors.ember,
        emberInk: GeneratedAgentFlowLightColors.emberInk,
        tileBg: GeneratedAgentFlowLightColors.tileBg,
        tileFg: GeneratedAgentFlowLightColors.tileFg,
        accent: Color(red: 42.0 / 255.0, green: 88.0 / 255.0, blue: 174.0 / 255.0),
        accentTint: GeneratedAgentFlowLightColors.tileBg,
        accentTintInk: Color(red: 34.0 / 255.0, green: 75.0 / 255.0, blue: 155.0 / 255.0),
        action: GeneratedAgentFlowLightColors.action,
        actionInk: GeneratedAgentFlowLightColors.actionInk,
        userBubbleBg: GeneratedAgentFlowLightColors.s2,
        userBubbleFg: GeneratedAgentFlowLightColors.fg,
        stopBg: Color(red: 246.0 / 255.0, green: 226.0 / 255.0, blue: 228.0 / 255.0),
        stopFg: Color(red: 185.0 / 255.0, green: 28.0 / 255.0, blue: 34.0 / 255.0),
        running: GeneratedAgentFlowLightColors.running,
        needs: GeneratedAgentFlowLightColors.needs,
        done: GeneratedAgentFlowLightColors.done,
        failed: GeneratedAgentFlowLightColors.failed,
        idle: GeneratedAgentFlowLightColors.idle,
        refusal: GeneratedAgentFlowLightColors.refusal,
        sealed: GeneratedAgentFlowLightColors.sealed,
        human: GeneratedAgentFlowLightColors.human,
        merged: GeneratedAgentFlowLightColors.merged,
        taint: GeneratedAgentFlowLightColors.taint,
        diffAdd: GeneratedAgentFlowLightColors.diffAdd,
        diffDel: GeneratedAgentFlowLightColors.diffDel,
        ring: GeneratedAgentFlowLightColors.ring,
        agents: [
            GeneratedAgentFlowLightColors.agent1,
            GeneratedAgentFlowLightColors.agent2,
            GeneratedAgentFlowLightColors.agent3,
            GeneratedAgentFlowLightColors.agent4,
            GeneratedAgentFlowLightColors.agent5,
            GeneratedAgentFlowLightColors.agent6,
            GeneratedAgentFlowLightColors.agent7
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

public enum AgentFlowLegacySpace {
    public static let v1: CGFloat = 1
    public static let v3: CGFloat = 3
    public static let v4_5: CGFloat = 4.5
    public static let v5: CGFloat = 5
    public static let v7: CGFloat = 7
    public static let v9: CGFloat = 9
    public static let v11: CGFloat = 11
    public static let v13: CGFloat = 13
    public static let v15: CGFloat = 15
    public static let v40: CGFloat = 40
    public static let v58: CGFloat = 58
}

public enum AgentFlowRadius {
    public static let xs: CGFloat = GeneratedAgentFlowRadius.xs
    public static let sm: CGFloat = GeneratedAgentFlowRadius.sm
    public static let md: CGFloat = GeneratedAgentFlowRadius.md
    public static let lg: CGFloat = GeneratedAgentFlowRadius.lg
    public static let xl: CGFloat = GeneratedAgentFlowRadius.xl
    public static let xl2: CGFloat = GeneratedAgentFlowRadius.xl2
    public static let pill: CGFloat = GeneratedAgentFlowRadius.pill
    public static let checkbox: CGFloat = 6
}

public enum AgentFlowLegacyRadius {
    public static let v2: CGFloat = 2
    public static let v3: CGFloat = 3
    public static let v24: CGFloat = 24
}

public enum AgentFlowBorder {
    public static let hairline: CGFloat = GeneratedAgentFlowBorder.hairline
    public static let focus: CGFloat = GeneratedAgentFlowBorder.focus
    public static let thick: CGFloat = GeneratedAgentFlowBorder.thick
    public static let badgeCutout: CGFloat = 1.5
    public static let progressRing: CGFloat = 1.5
}

public enum AgentFlowOpacity {
    public static let tintBg: Double = GeneratedAgentFlowOpacity.tintBg
    public static let tintBorder: Double = GeneratedAgentFlowOpacity.tintBorder
    public static let disabled: Double = GeneratedAgentFlowOpacity.disabled
    public static let muted: Double = GeneratedAgentFlowOpacity.muted
    public static let scrim: Double = GeneratedAgentFlowOpacity.scrim
}

public enum AgentFlowComponentSize {
    public static let iconSm: CGFloat = GeneratedAgentFlowComponentSize.iconSm
    public static let iconMd: CGFloat = GeneratedAgentFlowComponentSize.iconMd
    public static let iconLg: CGFloat = GeneratedAgentFlowComponentSize.iconLg
    public static let controlSm: CGFloat = GeneratedAgentFlowComponentSize.controlSm
    public static let controlMd: CGFloat = GeneratedAgentFlowComponentSize.controlMd
    public static let controlLg: CGFloat = GeneratedAgentFlowComponentSize.controlLg
    public static let avatarSm: CGFloat = GeneratedAgentFlowComponentSize.avatarSm
    public static let avatarMd: CGFloat = GeneratedAgentFlowComponentSize.avatarMd
    public static let avatarOpticalCutoff: CGFloat = 20
    public static let composerMaxWidth: CGFloat = GeneratedAgentFlowComponentSize.composerMaxWidth
    public static let composerMinHeight: CGFloat = GeneratedAgentFlowComponentSize.composerMinHeight
    public static let composerRadius: CGFloat = GeneratedAgentFlowComponentSize.composerRadius
    public static let composerButton: CGFloat = GeneratedAgentFlowComponentSize.composerButton
    public static let composerCompactButton: CGFloat = GeneratedAgentFlowComponentSize.composerCompactButton
    public static let composerPanel: CGFloat = GeneratedAgentFlowComponentSize.composerPanel
}

public enum AgentFlowTypeSize {
    public static let hero: CGFloat = GeneratedAgentFlowTypeSize.hero
    public static let display: CGFloat = GeneratedAgentFlowTypeSize.display
    public static let h2: CGFloat = GeneratedAgentFlowTypeSize.h2
    public static let title: CGFloat = GeneratedAgentFlowTypeSize.title
    public static let body: CGFloat = GeneratedAgentFlowTypeSize.body
    public static let ui: CGFloat = GeneratedAgentFlowTypeSize.ui
    public static let xxs: CGFloat = GeneratedAgentFlowTypeSize.xxs
    public static let xxxs: CGFloat = GeneratedAgentFlowTypeSize.xxxs
}

public enum AgentFlowLegacyTypeSize {
    public static let v9: CGFloat = 9
    public static let v10: CGFloat = 10
    public static let v11: CGFloat = 11
    public static let v12_5: CGFloat = 12.5
    public static let v14: CGFloat = 14
    public static let v18: CGFloat = 18
    public static let v19: CGFloat = 19
    public static let v30: CGFloat = 30
}

public enum AgentFlowBrandMetrics {
    public static let tileInsetRatio: CGFloat = 0.12
}

public enum AgentFlowFont {
    @MainActor
    public static func startHeading(width: CGFloat, scaledTitle: CGFloat) -> (font: Font, lineHeight: CGFloat, lineSpacing: CGFloat) {
        let scale = scaledTitle / AgentFlowTypeSize.title
        let size = AgentFlowLayout.startHeadingSize(width: width) * scale
        let lineHeight = AgentFlowLayout.startHeadingLineHeight(width: width) * scale
        #if canImport(UIKit)
        let nativeHeight = UIFont.systemFont(ofSize: size, weight: .bold).lineHeight
        #elseif canImport(AppKit)
        let nativeHeight = NSLayoutManager().defaultLineHeight(for: .systemFont(ofSize: size, weight: .bold))
        #else
        let nativeHeight = size
        #endif
        return (.system(size: size, weight: .bold), lineHeight, max(0, lineHeight - nativeHeight))
    }

    #if os(iOS)
    public static let hero = Font.system(.largeTitle, weight: .bold)
    public static let display = Font.system(.title, weight: .bold)
    public static let h2 = Font.system(.title3, weight: .bold)
    public static let title = Font.system(.callout, weight: .semibold)
    public static let body = Font.system(.callout, weight: .regular)
    public static let ui = Font.system(.subheadline, weight: .medium)
    public static let xxs = Font.system(.footnote, weight: .medium)
    public static let xxxs = Font.system(.caption, weight: .semibold)
    public static let mono = Font.system(.footnote, design: .monospaced, weight: .regular)
    public static let monoSmall = Font.system(.caption, design: .monospaced, weight: .medium)
    public static let monoXxs = Font.system(.caption2, design: .monospaced, weight: .semibold)
    #else
    public static let hero = Font.system(size: GeneratedAgentFlowTypeSize.hero, weight: .bold)
    public static let display = Font.system(size: GeneratedAgentFlowTypeSize.display, weight: .bold)
    public static let h2 = Font.system(size: GeneratedAgentFlowTypeSize.h2, weight: .bold)
    public static let title = Font.system(size: GeneratedAgentFlowTypeSize.title, weight: .semibold)
    public static let body = Font.system(size: GeneratedAgentFlowTypeSize.body, weight: .regular)
    public static let ui = Font.system(size: GeneratedAgentFlowTypeSize.ui, weight: .medium)
    public static let xxs = Font.system(size: GeneratedAgentFlowTypeSize.xxs, weight: .medium)
    public static let xxxs = Font.system(size: GeneratedAgentFlowTypeSize.xxxs, weight: .semibold)
    public static let mono = Font.system(size: GeneratedAgentFlowTypeSize.xxs, weight: .regular, design: .monospaced)
    public static let monoSmall = Font.system(size: GeneratedAgentFlowTypeSize.xxxs, weight: .medium, design: .monospaced)
    public static let monoXxs = Font.system(size: 11, weight: .semibold, design: .monospaced)
    #endif
}

public enum AgentFlowDuration {
    public static let d1: TimeInterval = GeneratedAgentFlowDuration.d1
    public static let d2: TimeInterval = GeneratedAgentFlowDuration.d2
    public static let d3: TimeInterval = GeneratedAgentFlowDuration.d3
    public static let d4: TimeInterval = GeneratedAgentFlowDuration.d4
}

public enum AgentFlowLayout {
    public static let connectionResultHeadingMinHeight: CGFloat = 21.6875
    public static let connectionCardInset = AgentFlowSpace.u3_5 + AgentFlowBorder.hairline
    public static let homeStarterRegularHeight: CGFloat = 456
    public static let drawerMaxWidth: CGFloat = 336
    public static let drawerBackdropWidth: CGFloat = 40
    public static let drawerRadius: CGFloat = 22
    public static let confirmationHeight: CGFloat = AgentFlowComponentSize.controlLg + AgentFlowSpace.u1
    /// Additive bottom clearance inside vertical ScrollViews so bottom cards, buttons, and captions never clip
    /// behind the translucent tab bar or home indicator across iPhone sizes and Dynamic Type scales.
    public static let scrollBottomClearance: CGFloat = 44
    /// Additive bottom clearance inside modal sheet ScrollViews above the home indicator or sticky sheet footer.
    public static let sheetBottomClearance: CGFloat = 36
    public static let drawerShadow = Color(shellRGBA: GeneratedAgentFlowShell.drawerShadow)
    public static let drawerShadowRadius = GeneratedAgentFlowShell.drawerShadowBlur / 2
    public static let drawerShadowOffsetX = GeneratedAgentFlowShell.drawerShadowOffsetX
    public static let composerBottomInset = AgentFlowSpace.u2
    public static let tabletMinWidth = GeneratedAgentFlowShell.tabletMinWidth
    public static let projectSplitMinWidth = GeneratedAgentFlowShell.projectSplitMinWidth
    public static let projectListWidth = GeneratedAgentFlowShell.projectListWidth
    public static let tabBarTopPadding = GeneratedAgentFlowShell.composerTabGap - composerBottomInset
    public static let tabBarItemGap = GeneratedAgentFlowShell.tabGap
    public static let tabBarItemHeight = GeneratedAgentFlowShell.tabHeight
    public static let tabBarInset = GeneratedAgentFlowShell.tabPadding
    public static let composerHorizontalInset = GeneratedAgentFlowShell.composerHorizontalInset
    public static let composerHeight = GeneratedAgentFlowShell.composerHeight
    public static let composerToolsFraction: CGFloat = 0.763
    public static let starterHeight = GeneratedAgentFlowShell.iosStartCardHeight
    public static let statusDotBorder = GeneratedAgentFlowShell.statusDotBorder
    public static let statusDotDiameter = GeneratedAgentFlowShell.statusDotSize + statusDotBorder * 2
    public static let tabBarBottomPadding = GeneratedAgentFlowShell.tabBottomGap
    public static let tabBarHorizontalMargin = GeneratedAgentFlowShell.tabHorizontalInset

    public static func windowControlsInset(window: CGSize, screen: CGSize, top: CGFloat) -> CGFloat {
        guard window.width < screen.width || window.height < screen.height else { return 0 }
        return max(0, controlMinHeight - top)
    }

    public static func startHeadingSize(width: CGFloat) -> CGFloat {
        let scaled = width * GeneratedAgentFlowShell.startHeadingWidthPermille / 1000
        return min(GeneratedAgentFlowShell.startHeadingMax, max(GeneratedAgentFlowShell.startHeadingSize, scaled))
    }

    public static func startHeadingLineHeight(width: CGFloat) -> CGFloat {
        startHeadingSize(width: width) * GeneratedAgentFlowShell.startHeadingLinePercent / 100
    }

    public static let screenHorizontalPadding: CGFloat = AgentFlowSpace.u5
    public static let headerMinHeight: CGFloat = 74
    public static let headerHorizontalPadding: CGFloat = 18
    public static let headerVerticalPadding: CGFloat = AgentFlowSpace.u3
    public static let controlMinHeight: CGFloat = AgentFlowComponentSize.controlMd
}

public enum AgentFlowMotion {
    public static let spring = Animation.spring(response: 0.28, dampingFraction: 0.78)
    public static let quickSpring = Animation.spring(response: 0.20, dampingFraction: 0.80)
    public static let pressScale: CGFloat = GeneratedAgentFlowMotion.pressScale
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

public struct SurfaceSwitchStyle: ToggleStyle {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    static let trackSize = CGSize(width: 44, height: 26)
    static let thumbSize: CGFloat = 20
    static let inset: CGFloat = 3

    public init() {}

    public func makeBody(configuration: Configuration) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button { configuration.isOn.toggle() } label: {
            HStack(spacing: AgentFlowSpace.u3) {
                configuration.label
                Spacer(minLength: 0)
                Capsule()
                    .fill(configuration.isOn ? palette.action : palette.line2)
                    .frame(width: Self.trackSize.width, height: Self.trackSize.height)
                    .overlay(alignment: configuration.isOn ? .trailing : .leading) {
                        Circle()
                            .fill(palette.s1)
                            .frame(width: Self.thumbSize, height: Self.thumbSize)
                            .padding(.horizontal, Self.inset)
                    }
                    .opacity(isEnabled ? 1 : AgentFlowOpacity.disabled)
            }
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
            .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: configuration.isOn)
        }
        .buttonStyle(.plain)
        .accessibilityRepresentation {
            Toggle(isOn: configuration.$isOn) { configuration.label }.toggleStyle(.switch)
        }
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
                            .overlay(shape.strokeBorder(disabledColors.border, lineWidth: AgentFlowBorder.hairline))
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
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .opacity(isEnabled ? 1.0 : AgentFlowOpacity.disabled)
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
            .overlay(shape.strokeBorder(palette.failed.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
            .opacity(isEnabled ? 1.0 : AgentFlowOpacity.disabled)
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
                lineWidth: AgentFlowBorder.hairline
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
            .overlay(shape.strokeBorder(borderColor ?? elevation.borderColor(in: palette), lineWidth: AgentFlowBorder.hairline))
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
