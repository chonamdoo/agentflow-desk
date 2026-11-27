import AgentFlowDomain
import SwiftUI

/// A 24-grid glyph made of filled and stroked SVG layers, copied from the design mockup so the
/// iOS tab icons, card_state badges and waiting.kind chips read the same as on desktop.
public struct DsGlyph: Sendable {
    public enum Layer: Sendable {
        case fill(String)
        case stroke(String, width: CGFloat = 1.75, dash: [CGFloat] = [])
    }

    public let layers: [Layer]

    public init(_ layers: [Layer]) {
        self.layers = layers
    }
}

public extension DsGlyph {
    static let queued = DsGlyph([.fill("M3.6 4.6a1.5 1.5 0 0 1 1.5-1.5h8a1.5 1.5 0 0 1 1.5 1.5v8a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5zm2.6 2.6v6.9a1.5 1.5 0 0 0 1.5 1.5h6.9v2.3a1.5 1.5 0 0 1-1.5 1.5h-8a1.5 1.5 0 0 1-1.5-1.5v-8a1.5 1.5 0 0 1 1.5-1.5z")])
    static let working = DsGlyph([.fill("M12 2.8a9.2 9.2 0 1 0 9.2 9.2 1.4 1.4 0 0 0-2.8 0A6.4 6.4 0 1 1 12 5.6Z")])
    static let needs = DsGlyph([.fill("M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM10.75 6.6h2.5l-.45 6.6h-1.6ZM12 15.2a1.5 1.5 0 1 1 0 3 1.5 1.5 0 0 1 0-3Z")])
    static let blocked = DsGlyph([.fill("M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM6.9 10.6h10.2v2.8H6.9Z")])
    static let paused = DsGlyph([.fill("M7 3.4h3.2a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9H7a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Zm6.8 0H17a.9.9 0 0 1 .9.9v15.4a.9.9 0 0 1-.9.9h-3.2a.9.9 0 0 1-.9-.9V4.3a.9.9 0 0 1 .9-.9Z")])
    static let ready = DsGlyph([.fill("M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM16.9 9.0l-1.95-1.95-4.35 4.35-1.55-1.55L7.1 11.8l3.5 3.5Z")])
    static let pullRequest = DsGlyph([
        .fill("M6.6 4.4a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm0 10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Zm10.8-10a2.6 2.6 0 1 1 0 5.2 2.6 2.6 0 0 1 0-5.2Z"),
        .stroke("M6.6 9.6v4.8"),
        .stroke("M14.8 7h-5.6"),
        .stroke("M17.4 9.6c0 3.2-2.6 4.8-5.6 4.8")
    ])
    static let merged = DsGlyph([
        .stroke("M5.2 4.2v4.3a4 4 0 0 0 4 4h5.4"),
        .stroke("M5.2 19.8v-4.6"),
        .fill("M13.6 8.4l4.4 4.1-4.4 4.1Z")
    ])
    static let aborting = DsGlyph([.stroke("M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4Z", width: 2.4, dash: [3.2, 3.6])])
    static let cancelled = DsGlyph([.fill("M12 2.8a9.2 9.2 0 1 0 0 18.4a9.2 9.2 0 1 0 0 -18.4ZM9.1 7.1 12 10l2.9-2.9 2 2L14 12l2.9 2.9-2 2L12 14l-2.9 2.9-2-2L10 12 7.1 9.1Z")])
    static let idle = DsGlyph([.fill("M12 7.2a4.8 4.8 0 1 1 0 9.6 4.8 4.8 0 0 1 0-9.6Z")])

    static let backoff = DsGlyph([
        .stroke("M3.4 17.6a8.6 8.6 0 1 1 17.2 0"),
        .stroke("M12 17.2 16 10.6"),
        .fill("M12 15.6a1.8 1.8 0 1 1 0 3.6 1.8 1.8 0 0 1 0-3.6Z")
    ])
    static let ci = DsGlyph([
        .stroke("M6.4 3.2h11.2"),
        .stroke("M6.4 20.8h11.2"),
        .stroke("M7.8 3.2c0 4.4 4.2 5.8 4.2 8.8s-4.2 4.4-4.2 8.8"),
        .stroke("M16.2 3.2c0 4.4-4.2 5.8-4.2 8.8s4.2 4.4 4.2 8.8")
    ])
    static let controller = DsGlyph([
        .stroke("M12 8.4a3.6 3.6 0 1 1 0 7.2 3.6 3.6 0 0 1 0-7.2Z"),
        .stroke("M12 2.6v2.4M12 19v2.4M2.6 12h2.4M19 12h2.4M5.4 5.4l1.7 1.7M16.9 16.9l1.7 1.7M18.6 5.4l-1.7 1.7M7.1 16.9l-1.7 1.7")
    ])

    static let tabHome = DsGlyph([
        .stroke("M3.6 10.6L12 3.8l8.4 6.8"),
        .stroke("M5.8 9.6v9.2a1.6 1.6 0 0 0 1.6 1.6h9.2a1.6 1.6 0 0 0 1.6-1.6V9.6"),
        .stroke("M9.8 20.4v-5.6a1.2 1.2 0 0 1 1.2-1.2h2a1.2 1.2 0 0 1 1.2 1.2v5.6")
    ])
    static let tabConfirmations = DsGlyph([
        .stroke("M4.2 5.2a2 2 0 0 1 2-2h11.6a2 2 0 0 1 2 2v13.6a2 2 0 0 1-2 2H6.2a2 2 0 0 1-2-2z"),
        .stroke("M8.2 12.2l2.6 2.6 5.2-5.4")
    ])
    static let tabProjects = DsGlyph([
        .stroke("M3.6 6.4a2 2 0 0 1 2-2h4.2l2 2.2h6.6a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H5.6a2 2 0 0 1-2-2z"),
        .stroke("M8 12.8h8")
    ])
    static let tabBots = DsGlyph([
        .stroke("M2.8 9.4a2.3 2.3 0 0 1 2.3-2.3h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-2.3 2.3H8.9L5.5 20v-3.1h-.4a2.3 2.3 0 0 1-2.3-2.3z"),
        .stroke("M8.4 4.6a2.3 2.3 0 0 1 2.1-1.4h8.4a2.3 2.3 0 0 1 2.3 2.3v5.2a2.3 2.3 0 0 1-1.5 2.2")
    ])

    static let workingStop = DsGlyph([
        .fill("M5.4 7a1.6 1.6 0 0 1 1.6-1.6h10a1.6 1.6 0 0 1 1.6 1.6v10a1.6 1.6 0 0 1-1.6 1.6H7A1.6 1.6 0 0 1 5.4 17Z")
    ])
    static let workingCheck = DsGlyph([
        .stroke("M4.8 12.6 10 17.8 19.2 6.8")
    ])
    static let workingChevronDown = DsGlyph([
        .stroke("M4.8 9 12 16.2 19.2 9")
    ])
    static let workingChevronUp = DsGlyph([
        .stroke("M4.8 15 12 7.8 19.2 15")
    ])
    static let workingThinking = DsGlyph([
        .stroke("M3.6 6.4a2.4 2.4 0 0 1 2.4-2.4h12a2.4 2.4 0 0 1 2.4 2.4v7.6a2.4 2.4 0 0 1-2.4 2.4h-7.3L6.6 20.4V16.4H6a2.4 2.4 0 0 1-2.4-2.4z"),
        .stroke("M7.6 8.6h8.8"),
        .stroke("M7.6 12.1h5.6")
    ])
    static let workingFolder = DsGlyph([
        .stroke("M3.6 5.2a1.8 1.8 0 0 1 1.8-1.8h3.9l2.1 3h7.2a1.8 1.8 0 0 1 1.8 1.8v10.6a1.8 1.8 0 0 1-1.8 1.8H5.4a1.8 1.8 0 0 1-1.8-1.8z")
    ])
    static let workingTerminal = DsGlyph([
        .stroke("M2.8 5.4a2 2 0 0 1 2-2h14.4a2 2 0 0 1 2 2v13.2a2 2 0 0 1-2 2H4.8a2 2 0 0 1-2-2z"),
        .stroke("M6.8 9.4 9.6 12l-2.8 2.6M12.6 15.2h4.6")
    ])
    static let workingRetry = DsGlyph([
        .stroke("M20.4 12a8.4 8.4 0 1 1-2.6-6.1"),
        .stroke("M20.8 4.2v5.4h-5.4")
    ])
    static let workingCopy = DsGlyph([
        .stroke("M8.6 8.6a2 2 0 0 1 2-2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2h-8a2 2 0 0 1-2-2z"),
        .stroke("M15.4 6.6V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v8.4a2 2 0 0 0 2 2h1.6")
    ])
    static let workingWarn = DsGlyph([
        .stroke("M12 3.2 21.4 19.8H2.6z"),
        .stroke("M12 9.4v4.4"),
        .fill("M12 15.9a1.4 1.4 0 1 1 0 2.8 1.4 1.4 0 0 1 0-2.8Z")
    ])
    static let workingBad = DsGlyph([
        .stroke("M5.6 5.6 18.4 18.4M18.4 5.6 5.6 18.4")
    ])
    static let workingInfo = DsGlyph([
        .stroke("M12 2.8a9.2 9.2 0 1 1 0 18.4 9.2 9.2 0 0 1 0-18.4Z"),
        .stroke("M12 11v6"),
        .fill("M12 6.4a1.35 1.35 0 1 1 0 2.7 1.35 1.35 0 0 1 0-2.7Z")
    ])
}

public extension CardState {
    var glyph: DsGlyph {
        switch self {
        case .queued: return .queued
        case .working: return .working
        case .needsYou: return .needs
        case .blocked: return .blocked
        case .paused: return .paused
        case .readyToMerge: return .ready
        case .prOpen: return .pullRequest
        case .merged: return .merged
        case .aborting: return .aborting
        case .cancelled: return .cancelled
        case .idle: return .idle
        }
    }
}

public extension WaitingKind {
    var glyph: DsGlyph {
        switch self {
        case .human: return .needs
        case .providerBackoff: return .backoff
        case .ci: return .ci
        case .controller: return .controller
        case .none: return .idle
        }
    }
}

public extension AppTab {
    var glyph: DsGlyph {
        switch self {
        case .home: return .tabHome
        case .confirmations: return .tabConfirmations
        case .projects: return .tabProjects
        case .bots: return .tabBots
        }
    }
}

/// Renders a `DsGlyph` in a square frame using the current foreground colour.
public struct DsGlyphView: View {
    private let glyph: DsGlyph
    private let size: CGFloat
    private let color: Color?

    public init(_ glyph: DsGlyph, size: CGFloat = 16, color: Color? = nil) {
        self.glyph = glyph
        self.size = size
        self.color = color
    }

    public var body: some View {
        let scale = size / 24
        ZStack {
            ForEach(Array(glyph.layers.enumerated()), id: \.offset) { _, layer in
                switch layer {
                case .fill(let data):
                    SvgPathShape(data).fill(style: FillStyle(eoFill: true))
                case .stroke(let data, let width, let dash):
                    SvgPathShape(data).stroke(
                        style: StrokeStyle(
                            lineWidth: width * scale,
                            lineCap: .round,
                            lineJoin: .round,
                            dash: dash.map { $0 * scale }
                        )
                    )
                }
            }
        }
        .frame(width: size, height: size)
        .foregroundStyle(color ?? Color.primary)
        .accessibilityHidden(true)
    }
}
