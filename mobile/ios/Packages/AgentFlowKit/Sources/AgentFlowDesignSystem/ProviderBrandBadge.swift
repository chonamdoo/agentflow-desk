import Foundation
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public enum ProviderBrandMark: Equatable, Sendable {
    case colorImage(slug: String, url: URL)
    case monoVector(slug: String, viewBox: CGFloat, pathData: String, evenOdd: Bool)

    public var slug: String {
        switch self {
        case .colorImage(let slug, _): return slug
        case .monoVector(let slug, _, _, _): return slug
        }
    }
}

private struct ProviderMonoVectorPayload: Decodable {
    let viewBox: Double
    let pathData: String
    let evenOdd: Bool
}

public enum ProviderBrandResolver {
    public static func slugCandidates(providerId: String, displayName: String) -> [String] {
        var candidates: [String] = []
        func appendSlug(_ raw: String) {
            let lowered = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let replaced = lowered.replacingOccurrences(
                of: "[^a-z0-9]+",
                with: "_",
                options: .regularExpression
            ).trimmingCharacters(in: CharacterSet(charactersIn: "_"))
            if !replaced.isEmpty && !candidates.contains(replaced) {
                candidates.append(replaced)
            }
            if let first = replaced.split(separator: "_").first.map(String.init),
               !first.isEmpty && !candidates.contains(first) {
                candidates.append(first)
            }
        }
        appendSlug(providerId)
        appendSlug(displayName)
        return candidates
    }

    public static func resolve(
        providerId: String,
        displayName: String,
        bundle: Bundle? = nil
    ) -> ProviderBrandMark? {
        let resolvedBundle = bundle ?? .module
        for slug in slugCandidates(providerId: providerId, displayName: displayName) {
            if let colorURL = resolvedBundle.url(forResource: "af_provider_color_\(slug)", withExtension: "png") {
                return .colorImage(slug: slug, url: colorURL)
            }
            if let monoURL = resolvedBundle.url(forResource: "af_provider_mono_\(slug)", withExtension: "json"),
               let data = try? Data(contentsOf: monoURL),
               let payload = try? JSONDecoder().decode(ProviderMonoVectorPayload.self, from: data),
               !payload.pathData.isEmpty,
               payload.viewBox > 0 {
                return .monoVector(
                    slug: slug,
                    viewBox: CGFloat(payload.viewBox),
                    pathData: payload.pathData,
                    evenOdd: payload.evenOdd
                )
            }
        }
        return nil
    }
}

public struct ProviderBrandBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let providerId: String
    private let displayName: String
    private let size: CGFloat
    private let showTile: Bool

    public init(
        providerId: String,
        displayName: String,
        size: CGFloat = AgentFlowComponentSize.avatarSm,
        showTile: Bool = true
    ) {
        self.providerId = providerId
        self.displayName = displayName
        self.size = size
        self.showTile = showTile
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let resolved = ProviderBrandResolver.resolve(providerId: providerId, displayName: displayName)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
        let iconSize = showTile ? size * 0.72 : size

        Group {
            if let resolved {
                markView(resolved, iconSize: iconSize, palette: palette)
            } else {
                Text(verbatim: fallbackInitial)
                    .font(AgentFlowFont.xxxs.weight(.bold))
                    .foregroundStyle(showTile ? palette.fg : palette.fg2)
                    .lineLimit(1)
            }
        }
        .frame(width: size, height: size)
        .background {
            if showTile {
                shape.fill(isDark ? palette.s3 : palette.bg)
            }
        }
        .overlay {
            if showTile {
                shape.strokeBorder(palette.mkl, lineWidth: AgentFlowBorder.hairline)
            }
        }
        .clipShape(shape)
        .accessibilityHidden(true)
    }

    private var fallbackInitial: String {
        let nameInitial = displayName.trimmingCharacters(in: .whitespacesAndNewlines).first
        let idInitial = providerId.trimmingCharacters(in: .whitespacesAndNewlines).first
        return (nameInitial ?? idInitial).map { String($0).uppercased() } ?? "?"
    }

    @ViewBuilder
    private func markView(_ mark: ProviderBrandMark, iconSize: CGFloat, palette: AgentFlowPalette) -> some View {
        switch mark {
        case .colorImage(_, let url):
            if let image = loadPlatformImage(url: url) {
                image
                    .resizable()
                    .scaledToFit()
                    .frame(width: iconSize, height: iconSize)
            } else {
                Text(verbatim: fallbackInitial)
                    .font(AgentFlowFont.xxxs.weight(.bold))
                    .foregroundStyle(palette.fg)
            }
        case .monoVector(_, let viewBox, let pathData, let evenOdd):
            SvgPathShape(pathData, viewBox: viewBox)
                .fill(palette.fg, style: FillStyle(eoFill: evenOdd))
                .frame(width: iconSize, height: iconSize)
        }
    }

    private func loadPlatformImage(url: URL) -> Image? {
        #if canImport(UIKit)
        guard let image = UIImage(contentsOfFile: url.path) else { return nil }
        return Image(uiImage: image)
        #elseif canImport(AppKit)
        guard let image = NSImage(contentsOf: url) else { return nil }
        return Image(nsImage: image)
        #else
        return nil
        #endif
    }
}
