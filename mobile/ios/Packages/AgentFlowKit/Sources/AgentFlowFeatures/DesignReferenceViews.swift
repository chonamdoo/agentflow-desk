import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif

/// 디자인 기준: reference pages that render the app's real components and enums.
public enum DesignReference: Hashable, Sendable {
    case statusBadges
    case botCharacters
    case tabNavigation
    case tokens

    public var title: String {
        switch self {
        case .statusBadges: return "상태 배지"
        case .botCharacters: return "봇 캐릭터"
        case .tabNavigation: return "탭 네비게이션"
        case .tokens: return "토큰·탭 타깃"
        }
    }
}

private struct ReferenceScroll<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    let title: String
    @ViewBuilder let content: Content

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) { content }
                .padding(AgentFlowSpace.u4)
        }
        .screenBackground(palette)
        .navigationTitle(title)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }
}

public struct StatusBadgesReferenceView: View {
    public init() {}

    public var body: some View {
        ReferenceScroll(title: DesignReference.statusBadges.title) {
            SectionHeading(text: "card_state \(CardState.allCases.count)")
            FlowRow { ForEach(CardState.allCases, id: \.self) { CardStateBadge(state: $0) } }
            SectionHeading(text: "색을 지워도 구분됩니다")
            FlowRow { ForEach(CardState.allCases, id: \.self) { CardStateBadge(state: $0) } }
                .saturation(0)
            SectionHeading(text: "waiting.kind \(WaitingKind.allCases.count)")
            FlowRow { ForEach(WaitingKind.allCases, id: \.self) { WaitingKindChip(kind: $0) } }
        }
    }
}

public struct BotCharactersReferenceView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return ReferenceScroll(title: DesignReference.botCharacters.title) {
            SectionHeading(text: "상태 \(BotCharacterState.allCases.count)종")
            LazyVGrid(columns: [GridItem(.adaptive(minimum: 96), spacing: AgentFlowSpace.u3)], spacing: AgentFlowSpace.u3) {
                ForEach(BotCharacterState.allCases, id: \.self) { state in
                    VStack(spacing: 6) {
                        BotCharacterView(seed: "reference-\(state.rawValue)", state: state, size: 56, groundColor: palette.bg)
                        Text(state.rawValue).font(AgentFlowFont.monoSmall).foregroundStyle(.secondary)
                            .lineLimit(1).minimumScaleFactor(0.7)
                    }
                    .frame(maxWidth: .infinity)
                }
            }
            SectionHeading(text: "16px 행")
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(BotCharacterState.allCases, id: \.self) { state in
                    BotCharacterView(seed: "reference-\(state.rawValue)", state: state, size: 16, groundColor: palette.bg)
                }
            }
            SectionHeading(text: "실루엣 \(BotSilhouette.allCases.count)")
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(Array(BotSilhouette.allCases.enumerated()), id: \.offset) { index, shape in
                    BotCharacterView(identity: BotVisualIdentity(silhouette: shape, hueIndex: index + 1), state: .idle, size: 34, groundColor: palette.bg)
                }
            }
        }
    }
}

public struct TabNavigationReferenceView: View {
    public init() {}

    public var body: some View {
        ReferenceScroll(title: DesignReference.tabNavigation.title) {
            ForEach(AppTab.allCases, id: \.self) { tab in
                SectionHeading(text: "\(tab.title) 선택")
                AgentFlowTabBar(selection: tab) { _ in }
                    .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
                    .allowsHitTesting(false)
            }
        }
    }
}

public struct TokensReferenceView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let device = Self.deviceMetrics
        return ReferenceScroll(title: DesignReference.tokens.title) {
                SectionHeading(text: "바탕")
                LazyVGrid(columns: [GridItem(.flexible()), GridItem(.flexible()), GridItem(.flexible())], spacing: 9) {
                    ForEach([
                        ("bg", palette.bg),
                        ("sunk", palette.sunk),
                        ("s1", palette.s1),
                        ("s2", palette.s2),
                        ("s3", palette.s3)
                    ], id: \.0) { item in
                        VStack(alignment: .leading, spacing: 5) {
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(item.1)
                                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: palette.hl))
                                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: 1))
                                .frame(height: 38)
                            Text(item.0).font(AgentFlowFont.monoXxs).foregroundStyle(palette.fg4)
                        }
                    }
                }
                SectionHeading(text: "상태색")
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 9), count: 5), spacing: 9) {
                    ForEach(StatusTone.allCases, id: \.self) { tone in
                        VStack(alignment: .leading, spacing: 4) {
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.color(for: tone))
                                .overlay(TopHighlightOverlay(cornerRadius: AgentFlowRadius.md, color: palette.hl))
                                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: 1))
                                .frame(height: 30)
                            Text(tone.rawValue).font(AgentFlowFont.monoXxs).foregroundStyle(palette.fg4).lineLimit(1)
                        }
                    }
                }
                SectionHeading(text: "이 기기")
                KeyValueCard(rows: [
                    ("화면", "\(Int(device.size.width)) × \(Int(device.size.height)) pt"),
                    ("safe area 위", "\(Int(device.insets.top)) pt"),
                    ("safe area 아래", "\(Int(device.insets.bottom)) pt"),
                    ("safe area 좌·우", "\(Int(device.insets.leading)) · \(Int(device.insets.trailing)) pt")
                ])
                SectionHeading(text: "간격")
                ForEach([("u1", AgentFlowSpace.u1), ("u2", AgentFlowSpace.u2), ("u3", AgentFlowSpace.u3), ("u4", AgentFlowSpace.u4),
                         ("u5", AgentFlowSpace.u5), ("u6", AgentFlowSpace.u6), ("u7", AgentFlowSpace.u7), ("u8", AgentFlowSpace.u8)], id: \.0) { item in
                    HStack(spacing: AgentFlowSpace.u3) {
                        Text(item.0).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3).frame(width: 28, alignment: .leading)
                        RoundedRectangle(cornerRadius: 2).fill(palette.running).frame(width: item.1, height: 10)
                        Text("\(Int(item.1)) pt").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                    }
                }
                SectionHeading(text: "탭 타깃")
                HStack(spacing: AgentFlowSpace.u3) {
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.running, lineWidth: 1.5)
                        .frame(width: 44, height: 44)
                    Text("최소 44 × 44 pt. 칩·버튼·행은 이보다 작게 만들지 않습니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                }
                SectionHeading(text: "모서리")
                FlowRow {
                    ForEach([("xs", AgentFlowRadius.xs), ("sm", AgentFlowRadius.sm), ("md", AgentFlowRadius.md), ("lg", AgentFlowRadius.lg), ("xl", AgentFlowRadius.xl)], id: \.0) { item in
                        VStack(spacing: 4) {
                            RoundedRectangle(cornerRadius: item.1, style: .continuous).fill(palette.s3).frame(width: 44, height: 44)
                            Text("\(item.0) \(Int(item.1))").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        }
                    }
                }
        }
    }

    /// Real window size and safe-area insets of this device.
    private static var deviceMetrics: (size: CGSize, insets: EdgeInsets) {
        #if canImport(UIKit)
        let window = UIApplication.shared.connectedScenes
            .compactMap { $0 as? UIWindowScene }.flatMap(\.windows).first { $0.isKeyWindow }
        if let window {
            let i = window.safeAreaInsets
            return (window.bounds.size, EdgeInsets(top: i.top, leading: i.left, bottom: i.bottom, trailing: i.right))
        }
        #endif
        return (.zero, EdgeInsets())
    }
}

/// Wrapping row of badges.
private struct FlowRow<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        FlowLayout(spacing: AgentFlowSpace.u2) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct FlowLayout: Layout {
    var spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(width: proposal.width ?? 320, subviews: subviews).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let result = arrange(width: bounds.width, subviews: subviews)
        for (index, origin) in result.origins.enumerated() {
            subviews[index].place(at: CGPoint(x: bounds.minX + origin.x, y: bounds.minY + origin.y), proposal: .unspecified)
        }
    }

    private func arrange(width: CGFloat, subviews: Subviews) -> (size: CGSize, origins: [CGPoint]) {
        var origins: [CGPoint] = []
        var x: CGFloat = 0, y: CGFloat = 0, rowHeight: CGFloat = 0, maxX: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width { x = 0; y += rowHeight + spacing; rowHeight = 0 }
            origins.append(CGPoint(x: x, y: y))
            x += size.width + spacing
            rowHeight = max(rowHeight, size.height)
            maxX = max(maxX, x - spacing)
        }
        return (CGSize(width: maxX, height: y + rowHeight), origins)
    }
}
