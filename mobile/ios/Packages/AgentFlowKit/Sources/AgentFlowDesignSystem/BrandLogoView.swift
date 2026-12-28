import SwiftUI
#if os(iOS)
import UIKit
#endif

public struct BrandMarkShape: Shape {
    private static let catPathData =
        "M3.0 6.5 C2.7 4.7 2.9 2.7 3.7 2.4 C4.5 2.0 5.9 3.3 6.7 4.1 C7.5 3.9 8.5 3.9 9.3 4.1 C10.1 3.3 11.5 2.0 12.3 2.4 C13.1 2.7 13.3 4.7 13.0 6.5 C14.3 7.9 14.8 9.6 14.2 11.3 C13.4 13.5 11.0 14.5 8.0 14.5 C5.0 14.5 2.6 13.5 1.8 11.3 C1.2 9.6 1.7 7.9 3.0 6.5 Z M4.7 7.6 A0.9 0.9 0 0 1 6.5 7.6 L6.5 9.4 A0.9 0.9 0 0 1 4.7 9.4 Z M9.5 7.6 A0.9 0.9 0 0 1 11.3 7.6 L11.3 9.4 A0.9 0.9 0 0 1 9.5 9.4 Z M6.6 10.6 C7.1 11.3 7.6 11.3 8.0 10.8 C8.4 11.3 8.9 11.3 9.4 10.6 L9.9 11.0 C9.2 12.0 8.5 12.0 8.0 11.5 C7.5 12.0 6.8 12.0 6.1 11.0 Z"

    public init() {}

    public func path(in rect: CGRect) -> Path {
        SvgPathShape(Self.catPathData, viewBox: 16).path(in: rect)
    }
}

public struct NaraBrandSquircleShape: Shape {
    private static let squirclePathData =
        "M64 2 C92 2 104 2 114 9 C125 17 126 29 126 64 C126 99 125 111 114 119 C104 126 92 126 64 126 C36 126 24 126 14 119 C3 111 2 99 2 64 C2 29 3 17 14 9 C24 2 36 2 64 2 Z"

    public init() {}

    public func path(in rect: CGRect) -> Path {
        SvgPathShape(Self.squirclePathData, viewBox: 128).path(in: rect)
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

    public static func innerRingColor(for colorScheme: ColorScheme) -> Color {
        AgentFlowPalette.resolved(for: colorScheme).mkl
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        #if os(iOS)
        if showTile, let image = UIImage(named: "icon-192x192") {
            Image(uiImage: image)
                .resizable()
                .scaledToFit()
                .frame(width: size, height: size)
                .overlay {
                    innerRing(color: palette.mkl)
                }
                .accessibilityLabel("Nara")
        } else {
            drawnMark
        }
        #else
        drawnMark
        #endif
    }

    private func innerRing(color: Color) -> some View {
        let shape = NaraBrandSquircleShape()
        return shape
            .stroke(color, lineWidth: 2)
            .clipShape(shape)
            .allowsHitTesting(false)
    }

    private var drawnMark: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tileRadius = size * 0.24
        return ZStack {
            if showTile {
                RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                    .fill(palette.tileBg)
                    .overlay(TopHighlightOverlay(cornerRadius: tileRadius, color: Color.white.opacity(0.09)))
                    .overlay(
                        RoundedRectangle(cornerRadius: tileRadius, style: .continuous)
                            .strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline)
                    )
                    .overlay {
                        innerRing(color: palette.mkl)
                    }
            }
            BrandMarkShape()
                .fill(palette.tileFg, style: FillStyle(eoFill: true))
                .padding(showTile ? size * AgentFlowBrandMetrics.tileInsetRatio : 0)
        }
        .frame(width: size, height: size)
        .accessibilityLabel("Nara")
    }
}
