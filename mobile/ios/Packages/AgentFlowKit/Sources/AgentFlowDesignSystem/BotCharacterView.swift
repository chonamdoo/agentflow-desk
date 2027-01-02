import AgentFlowDomain
import SwiftUI

public struct BotCharacterView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let identity: BotVisualIdentity
    private let preset: BotProfilePreset
    private let state: BotCharacterState
    private let size: CGFloat
    private let groundColor: Color?
    private let showPip: Bool

    public init(
        identity: BotVisualIdentity,
        preset: BotProfilePreset? = nil,
        state: BotCharacterState = .working,
        size: CGFloat = AgentFlowComponentSize.avatarMd,
        groundColor: Color? = nil,
        showPip: Bool = true
    ) {
        self.identity = identity
        self.preset = preset ?? identity.profilePreset
        self.state = state
        self.size = size
        self.groundColor = groundColor
        self.showPip = showPip
    }

    public init(
        seed: String,
        preset: BotProfilePreset? = nil,
        state: BotCharacterState = .working,
        size: CGFloat = AgentFlowComponentSize.avatarMd,
        groundColor: Color? = nil,
        showPip: Bool = true
    ) {
        let resolvedPreset = preset ?? BotProfilePreset.resolve(avatarSeed: seed, fallbackKey: seed)
        self.init(
            identity: BotVisualIdentity.derived(from: seed),
            preset: resolvedPreset,
            state: state,
            size: size,
            groundColor: groundColor,
            showPip: showPip
        )
    }

    var isSmallOpticalMaster: Bool {
        size <= AgentFlowComponentSize.avatarOpticalCutoff
    }

    private var presetImage: Image? {
        #if canImport(UIKit)
        let traits = UITraitCollection(userInterfaceStyle: colorScheme == .dark ? .dark : .light)
        guard let sheet = UIImage(named: "BotProfiles", in: .main, compatibleWith: traits)?.cgImage else { return nil }
        let side = 4
        let tile = sheet.width / side
        let column = preset.rawValue % side
        let row = preset.rawValue / side
        let rect = CGRect(x: column * tile, y: row * tile, width: tile, height: tile)
        guard let image = sheet.cropping(to: rect) else { return nil }
        return Image(decorative: image, scale: 1)
        #else
        return nil
        #endif
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let headFill = palette.agentColor(index: identity.hueIndex)
        let ground = groundColor ?? palette.s1
        let pipColor = palette.color(for: state.tone)

        let profile = presetImage
        Canvas { context, canvasSize in
            let s = min(canvasSize.width, canvasSize.height) / 100.0
            if let profile {
                context.draw(profile, in: CGRect(origin: .zero, size: canvasSize))
            } else {
                let headPath = buildHeadPath(
                    silhouette: isSmallOpticalMaster ? .circle : identity.silhouette,
                    compact: isSmallOpticalMaster,
                    scale: s
                )
                context.fill(headPath, with: .color(headFill))

                drawEyes(
                    in: &context,
                    state: state,
                    compact: isSmallOpticalMaster,
                    scale: s,
                    ground: ground == .clear ? palette.s1 : ground
                )
            }

            if showPip {
                let notchRadius: CGFloat = (isSmallOpticalMaster ? 23.0 : 20.0) * s
                let pipRadius: CGFloat = (isSmallOpticalMaster ? 16.0 : 13.0) * s
                let center = CGPoint(x: 78.0 * s, y: 78.0 * s)

                let notchRect = CGRect(
                    x: center.x - notchRadius,
                    y: center.y - notchRadius,
                    width: notchRadius * 2,
                    height: notchRadius * 2
                )
                context.blendMode = .copy
                context.fill(Path(ellipseIn: notchRect), with: .color(ground))
                context.blendMode = .normal

                let pipRect = CGRect(
                    x: center.x - pipRadius,
                    y: center.y - pipRadius,
                    width: pipRadius * 2,
                    height: pipRadius * 2
                )
                context.fill(Path(ellipseIn: pipRect), with: .color(pipColor))
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel(accessibilityTitle)
    }

    private var accessibilityTitle: String {
        let status = "봇 상태 \(state.localizedLabelKo)"
        return "\(preset.localizedLabelKo), \(status)"
    }

    private func buildHeadPath(silhouette: BotSilhouette, compact: Bool, scale s: CGFloat) -> Path {
        if compact {
            return Path(ellipseIn: CGRect(x: 7 * s, y: 5 * s, width: 86 * s, height: 86 * s))
        }
        switch silhouette {
        case .circle:
            return Path(ellipseIn: CGRect(x: 6 * s, y: 6 * s, width: 88 * s, height: 88 * s))
        case .hex:
            var path = Path()
            path.move(to: CGPoint(x: 50 * s, y: 5 * s))
            path.addLine(to: CGPoint(x: 86 * s, y: 25.5 * s))
            path.addLine(to: CGPoint(x: 86 * s, y: 74.5 * s))
            path.addLine(to: CGPoint(x: 50 * s, y: 95 * s))
            path.addLine(to: CGPoint(x: 14 * s, y: 74.5 * s))
            path.addLine(to: CGPoint(x: 14 * s, y: 25.5 * s))
            path.closeSubpath()
            return path
        case .drop:
            var path = Path()
            path.move(to: CGPoint(x: 50 * s, y: 5 * s))
            path.addCurve(
                to: CGPoint(x: 88 * s, y: 55 * s),
                control1: CGPoint(x: 72 * s, y: 21 * s),
                control2: CGPoint(x: 88 * s, y: 37 * s)
            )
            path.addArc(
                center: CGPoint(x: 50 * s, y: 55 * s),
                radius: 38 * s,
                startAngle: .degrees(0),
                endAngle: .degrees(180),
                clockwise: false
            )
            path.addCurve(
                to: CGPoint(x: 50 * s, y: 5 * s),
                control1: CGPoint(x: 12 * s, y: 37 * s),
                control2: CGPoint(x: 28 * s, y: 21 * s)
            )
            path.closeSubpath()
            return path
        case .tri:
            return SvgPathShape(
                "M50 7c5 0 8 2 11 7l29 50c5 9 1 18-9 20H19c-10-2-14-11-9-20l29-50c3-5 6-7 11-7z",
                viewBox: 100
            ).path(in: CGRect(x: 0, y: 0, width: 100 * s, height: 100 * s))
        case .cloud:
            return SvgPathShape(
                "M31 25a21 21 0 0 1 38-6 19 19 0 0 1 19 25 20 20 0 0 1-9 36 23 23 0 0 1-33 7 22 22 0 0 1-33-14 21 21 0 0 1 4-31 20 20 0 0 1 14-17z",
                viewBox: 100
            ).path(in: CGRect(x: 0, y: 0, width: 100 * s, height: 100 * s))
        case .shield:
            var path = Path()
            path.move(to: CGPoint(x: 50 * s, y: 5 * s))
            path.addLine(to: CGPoint(x: 86 * s, y: 18 * s))
            path.addLine(to: CGPoint(x: 86 * s, y: 51 * s))
            path.addCurve(
                to: CGPoint(x: 50 * s, y: 95 * s),
                control1: CGPoint(x: 86 * s, y: 75 * s),
                control2: CGPoint(x: 71 * s, y: 89 * s)
            )
            path.addCurve(
                to: CGPoint(x: 14 * s, y: 51 * s),
                control1: CGPoint(x: 29 * s, y: 89 * s),
                control2: CGPoint(x: 14 * s, y: 75 * s)
            )
            path.addLine(to: CGPoint(x: 14 * s, y: 18 * s))
            path.closeSubpath()
            return path
        case .egg:
            var path = Path()
            path.move(to: CGPoint(x: 50 * s, y: 5 * s))
            path.addCurve(
                to: CGPoint(x: 86 * s, y: 53 * s),
                control1: CGPoint(x: 71 * s, y: 5 * s),
                control2: CGPoint(x: 86 * s, y: 29 * s)
            )
            path.addArc(
                center: CGPoint(x: 50 * s, y: 53 * s),
                radius: 36 * s,
                startAngle: .degrees(0),
                endAngle: .degrees(180),
                clockwise: false
            )
            path.addCurve(
                to: CGPoint(x: 50 * s, y: 5 * s),
                control1: CGPoint(x: 14 * s, y: 29 * s),
                control2: CGPoint(x: 29 * s, y: 5 * s)
            )
            path.closeSubpath()
            return path
        }
    }

    private func drawEyes(
        in context: inout GraphicsContext,
        state: BotCharacterState,
        compact: Bool,
        scale s: CGFloat,
        ground: Color
    ) {
        func roundedRect(_ x: CGFloat, _ y: CGFloat, _ w: CGFloat, _ h: CGFloat, _ r: CGFloat) {
            let rect = CGRect(x: x * s, y: y * s, width: w * s, height: h * s)
            let path = Path(roundedRect: rect, cornerRadius: r * s)
            context.fill(path, with: .color(ground))
        }

        switch state {
        case .working:
            if compact {
                roundedRect(21, 31, 22, 28, 11)
                roundedRect(55, 25, 20, 26, 10)
            } else {
                roundedRect(30, 34, 17, 21.5, 8.5)
                roundedRect(54, 28, 15.5, 19.5, 7.75)
            }
        case .needsYou:
            if compact {
                roundedRect(23, 24, 18, 31, 9)
                roundedRect(57, 18, 17, 29, 8.5)
            } else {
                roundedRect(30, 27, 13.5, 24, 6.75)
                roundedRect(55.5, 22, 12.5, 22, 6.25)
            }
        case .blocked:
            if compact {
                roundedRect(18, 41, 27, 9, 4.5)
                roundedRect(53, 37, 25, 9, 4.5)
            } else {
                roundedRect(28, 41, 20, 6.5, 3.25)
                roundedRect(54, 38, 18, 6.5, 3.25)
            }
        case .humanControl:
            if compact {
                roundedRect(14, 35, 64, 19, 9.5)
            } else {
                roundedRect(24, 35, 52, 15, 7.5)
            }
        case .paused:
            if compact {
                roundedRect(26, 29, 10, 32, 5)
                roundedRect(58, 29, 10, 32, 5)
            } else {
                roundedRect(33, 31, 7.5, 25, 3.75)
                roundedRect(57, 31, 7.5, 25, 3.75)
            }
        case .readyToMerge:
            let strokeWidth: CGFloat = (compact ? 9.0 : 6.5) * s
            let style = StrokeStyle(lineWidth: strokeWidth, lineCap: .round)
            let box = CGRect(x: 0, y: 0, width: 100 * s, height: 100 * s)
            if compact {
                context.stroke(SvgPathShape("M20 48c4-10 18-10 22 0", viewBox: 100).path(in: box), with: .color(ground), style: style)
                context.stroke(SvgPathShape("M54 43c3.6-9.5 16.4-9.5 20 0", viewBox: 100).path(in: box), with: .color(ground), style: style)
            } else {
                context.stroke(SvgPathShape("M29 46c3-8 14-8 17 0", viewBox: 100).path(in: box), with: .color(ground), style: style)
                context.stroke(SvgPathShape("M54 41c2.8-7.5 13-7.5 15.6 0", viewBox: 100).path(in: box), with: .color(ground), style: style)
            }
        case .cancelled:
            let c1 = compact ? CGPoint(x: 32 * s, y: 46 * s) : CGPoint(x: 38 * s, y: 45 * s)
            let c2 = compact ? CGPoint(x: 64 * s, y: 41 * s) : CGPoint(x: 62 * s, y: 40 * s)
            let r1: CGFloat = (compact ? 7.5 : 5.5) * s
            let r2: CGFloat = (compact ? 7.0 : 5.0) * s
            context.fill(
                Path(ellipseIn: CGRect(x: c1.x - r1, y: c1.y - r1, width: r1 * 2, height: r1 * 2)),
                with: .color(ground)
            )
            context.fill(
                Path(ellipseIn: CGRect(x: c2.x - r2, y: c2.y - r2, width: r2 * 2, height: r2 * 2)),
                with: .color(ground)
            )
        case .estopped:
            let sw: CGFloat = (compact ? 8.0 : 6.0) * s
            let c1 = compact ? CGPoint(x: 32 * s, y: 46 * s) : CGPoint(x: 38 * s, y: 45 * s)
            let c2 = compact ? CGPoint(x: 64 * s, y: 41 * s) : CGPoint(x: 62 * s, y: 40 * s)
            let r1: CGFloat = (compact ? 12.5 : 10.0) * s
            let r2: CGFloat = (compact ? 11.5 : 9.0) * s
            context.stroke(
                Path(ellipseIn: CGRect(x: c1.x - r1, y: c1.y - r1, width: r1 * 2, height: r1 * 2)),
                with: .color(ground),
                lineWidth: sw
            )
            context.stroke(
                Path(ellipseIn: CGRect(x: c2.x - r2, y: c2.y - r2, width: r2 * 2, height: r2 * 2)),
                with: .color(ground),
                lineWidth: sw
            )
        case .idle:
            if compact {
                roundedRect(21, 39, 22, 14, 7)
                roundedRect(55, 34, 20, 13, 6.5)
            } else {
                roundedRect(30, 40, 17, 11, 5.5)
                roundedRect(54, 35, 15.5, 10, 5)
            }
        }
    }
}
