import SwiftUI

public struct BrandMonogramShape: Shape {
    public init() {}

    public func path(in rect: CGRect) -> Path {
        let scale = min(rect.width, rect.height) / 1024.0
        let offsetX = rect.minX + (rect.width - 1024.0 * scale) / 2.0
        let offsetY = rect.minY + (rect.height - 1024.0 * scale) / 2.0

        func pt(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
            CGPoint(x: offsetX + x * scale, y: offsetY + y * scale)
        }

        var path = Path()
        path.move(to: pt(478, 190))
        path.addLine(to: pt(546, 190))
        path.addQuadCurve(to: pt(587, 218), control: pt(575, 190))
        path.addLine(to: pt(783, 738))
        path.addQuadCurve(to: pt(746, 792), control: pt(796, 774))
        path.addLine(to: pt(706, 792))
        path.addQuadCurve(to: pt(665, 764), control: pt(677, 792))
        path.addLine(to: pt(512, 400))
        path.addLine(to: pt(359, 764))
        path.addQuadCurve(to: pt(318, 792), control: pt(347, 792))
        path.addLine(to: pt(278, 792))
        path.addQuadCurve(to: pt(241, 738), control: pt(228, 774))
        path.addLine(to: pt(437, 218))
        path.addQuadCurve(to: pt(478, 190), control: pt(449, 190))
        path.closeSubpath()

        let barRect = CGRect(
            x: offsetX + 372 * scale,
            y: offsetY + 588 * scale,
            width: 280 * scale,
            height: 90 * scale
        )
        path.addRoundedRect(
            in: barRect,
            cornerSize: CGSize(width: 45 * scale, height: 45 * scale)
        )
        return path
    }
}

public struct BrandLogoView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let size: CGFloat
    private let showTile: Bool

    public init(size: CGFloat = 28, showTile: Bool = true) {
        self.size = size
        self.showTile = showTile
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tileRadius = size * 0.24
        ZStack {
            if showTile {
                RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                    .fill(palette.tileBg)
                    .overlay(TopHighlightOverlay(cornerRadius: tileRadius, color: Color.white.opacity(0.09)))
                    .overlay(
                        RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: 1)
                    )
            }
            BrandMonogramShape()
                .fill(showTile ? palette.tileFg : palette.ember)
                .padding(showTile ? size * 0.12 : 0)
        }
        .frame(width: size, height: size)
        .accessibilityLabel("AgentFlow")
    }
}
