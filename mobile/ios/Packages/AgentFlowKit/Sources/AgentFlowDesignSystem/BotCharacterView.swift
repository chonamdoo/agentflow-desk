import AgentFlowDomain
import SwiftUI

public struct BotCharacterView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let identity: BotVisualIdentity
    private let state: BotCharacterState
    private let size: CGFloat
    private let groundColor: Color?
    private let showPip: Bool

    public init(
        identity: BotVisualIdentity,
        state: BotCharacterState = .working,
        size: CGFloat = 34,
        groundColor: Color? = nil,
        showPip: Bool = true
    ) {
        self.identity = identity
        self.state = state
        self.size = size
        self.groundColor = groundColor
        self.showPip = showPip
    }

    public init(
        seed: String,
        state: BotCharacterState = .working,
        size: CGFloat = 34,
        groundColor: Color? = nil,
        showPip: Bool = true
    ) {
        self.init(
            identity: BotVisualIdentity.derived(from: seed),
            state: state,
            size: size,
            groundColor: groundColor,
            showPip: showPip
        )
    }

    private var isSmallOpticalMaster: Bool {
        size <= 20
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let headFill = palette.agentColor(index: identity.hueIndex)
        let ground = groundColor ?? palette.s1
        let pipColor = palette.color(for: state.tone)

        Canvas { context, canvasSize in
            let s = min(canvasSize.width, canvasSize.height) / 100.0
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
                ground: ground
            )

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
                context.fill(Path(ellipseIn: notchRect), with: .color(ground))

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
        .accessibilityLabel("Bot status \(state.rawValue)")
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
            var path = Path()
            path.move(to: CGPoint(x: 50 * s, y: 8 * s))
            path.addQuadCurve(to: CGPoint(x: 88 * s, y: 76 * s), control: CGPoint(x: 74 * s, y: 40 * s))
            path.addQuadCurve(to: CGPoint(x: 76 * s, y: 88 * s), control: CGPoint(x: 92 * s, y: 86 * s))
            path.addLine(to: CGPoint(x: 24 * s, y: 88 * s))
            path.addQuadCurve(to: CGPoint(x: 12 * s, y: 76 * s), control: CGPoint(x: 8 * s, y: 86 * s))
            path.addQuadCurve(to: CGPoint(x: 50 * s, y: 8 * s), control: CGPoint(x: 26 * s, y: 40 * s))
            path.closeSubpath()
            return path
        case .cloud:
            var path = Path()
            path.addEllipse(in: CGRect(x: 26 * s, y: 8 * s, width: 48 * s, height: 46 * s))
            path.addEllipse(in: CGRect(x: 10 * s, y: 26 * s, width: 44 * s, height: 44 * s))
            path.addEllipse(in: CGRect(x: 46 * s, y: 24 * s, width: 44 * s, height: 46 * s))
            path.addEllipse(in: CGRect(x: 20 * s, y: 44 * s, width: 60 * s, height: 46 * s))
            return path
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
            let strokeWidth: CGFloat = (compact ? 8.0 : 6.5) * s
            var left = Path()
            left.move(to: CGPoint(x: 29 * s, y: 46 * s))
            left.addQuadCurve(to: CGPoint(x: 46 * s, y: 46 * s), control: CGPoint(x: 37.5 * s, y: 34 * s))
            var right = Path()
            right.move(to: CGPoint(x: 54 * s, y: 41 * s))
            right.addQuadCurve(to: CGPoint(x: 69.6 * s, y: 41 * s), control: CGPoint(x: 61.8 * s, y: 30 * s))
            let style = StrokeStyle(lineWidth: strokeWidth, lineCap: .round)
            context.stroke(left, with: .color(ground), style: style)
            context.stroke(right, with: .color(ground), style: style)
        case .cancelled:
            let r1: CGFloat = (compact ? 7.5 : 5.5) * s
            let r2: CGFloat = (compact ? 7.0 : 5.0) * s
            context.fill(
                Path(ellipseIn: CGRect(x: 38 * s - r1, y: 45 * s - r1, width: r1 * 2, height: r1 * 2)),
                with: .color(ground)
            )
            context.fill(
                Path(ellipseIn: CGRect(x: 62 * s - r2, y: 40 * s - r2, width: r2 * 2, height: r2 * 2)),
                with: .color(ground)
            )
        case .estopped:
            let sw: CGFloat = (compact ? 7.0 : 6.0) * s
            let r1: CGFloat = 10 * s
            let r2: CGFloat = 9 * s
            context.stroke(
                Path(ellipseIn: CGRect(x: 38 * s - r1, y: 45 * s - r1, width: r1 * 2, height: r1 * 2)),
                with: .color(ground),
                lineWidth: sw
            )
            context.stroke(
                Path(ellipseIn: CGRect(x: 62 * s - r2, y: 40 * s - r2, width: r2 * 2, height: r2 * 2)),
                with: .color(ground),
                lineWidth: sw
            )
        case .idle:
            if compact {
                roundedRect(22, 40, 21, 13, 6.5)
                roundedRect(55, 35, 19, 12, 6)
            } else {
                roundedRect(30, 40, 17, 11, 5.5)
                roundedRect(54, 35, 15.5, 10, 5)
            }
        }
    }
}
