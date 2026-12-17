import SwiftUI
#if os(iOS)
import UIKit
#endif

public struct BrandMonogramShape: Shape {
    private static let aPathData =
        "M478 190h68a44 44 0 0 1 41 28l196 520a40 40 0 0 1-37 54h-40a44 44 0 0 1-41-28L512 400 359 764a44 44 0 0 1-41 28h-40a40 40 0 0 1-37-54l196-520a44 44 0 0 1 41-28Z"

    private let opticalSmall: Bool

    public init(opticalSmall: Bool = false) {
        self.opticalSmall = opticalSmall
    }

    public func path(in rect: CGRect) -> Path {
        let scale = min(rect.width, rect.height) / 1024.0
        let offsetX = rect.minX + (rect.width - 1024.0 * scale) / 2.0
        let offsetY = rect.minY + (rect.height - 1024.0 * scale) / 2.0

        var path = SvgPathShape(Self.aPathData, viewBox: 1024).path(in: rect)

        let barRect: CGRect
        let barCorner: CGFloat
        if opticalSmall {
            barRect = CGRect(
                x: offsetX + 358 * scale,
                y: offsetY + 574 * scale,
                width: 308 * scale,
                height: 118 * scale
            )
            barCorner = 59 * scale
        } else {
            barRect = CGRect(
                x: offsetX + 372 * scale,
                y: offsetY + 588 * scale,
                width: 280 * scale,
                height: 90 * scale
            )
            barCorner = 45 * scale
        }

        path.addRoundedRect(
            in: barRect,
            cornerSize: CGSize(width: barCorner, height: barCorner)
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
        #if os(iOS)
        if showTile, let image = UIImage(named: "AppIcon-iphone-60") {
            Image(uiImage: image)
                .resizable()
                .scaledToFit()
                .frame(width: size, height: size)
                .clipShape(RoundedRectangle(cornerRadius: size * 0.24, style: .continuous))
                .accessibilityLabel("AgentFlow")
        } else {
            monogram
        }
        #else
        monogram
        #endif
    }

    private var monogram: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tileRadius = size * 0.24
        let useSmallOptical = !showTile && size <= 22
        let fill = palette.tileFg
        return ZStack {
            if showTile {
                RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                    .fill(palette.tileBg)
                    .overlay(TopHighlightOverlay(cornerRadius: tileRadius, color: Color.white.opacity(0.09)))
                    .overlay(
                        RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                    )
            }
            ZStack {
                BrandMonogramShape(opticalSmall: useSmallOptical)
                    .fill(fill)
                if useSmallOptical {
                    BrandMonogramShape(opticalSmall: true)
                        .stroke(fill, style: StrokeStyle(lineWidth: size * (36.0 / 1024.0), lineJoin: .round))
                }
            }
            .padding(showTile ? size * AgentFlowBrandMetrics.tileInsetRatio : 0)
        }
        .frame(width: size, height: size)
        .accessibilityLabel("AgentFlow")
    }
}
