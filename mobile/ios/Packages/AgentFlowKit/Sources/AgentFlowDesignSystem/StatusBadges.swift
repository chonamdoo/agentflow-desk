import AgentFlowDomain
import SwiftUI
#if os(iOS)
import UIKit
#endif

/// card_state badge: glyph first, so the state reads without colour.
public struct CardStateBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: CardState
    private let rawLabel: String?

    /// `rawLabel` is the server's own word for a state this app does not know; it replaces the label.
    public init(state: CardState, rawLabel: String? = nil) {
        self.state = state
        self.rawLabel = rawLabel
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let tint = palette.color(for: state.tone)
        let textColor = palette.badgeTextColor(for: state.tone, isDark: isDark)
        HStack(spacing: AgentFlowLegacySpace.v5) {
            DsGlyphView(state.glyph, size: AgentFlowComponentSize.iconSm, color: tint)
            Text(rawLabel ?? state.localizedLabelKo)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(textColor)
                .lineLimit(1)
                .fixedSize()
        }
        .padding(.leading, AgentFlowLegacySpace.v7)
        .padding(.trailing, AgentFlowLegacySpace.v9)
        .padding(.vertical, AgentFlowLegacySpace.v3)
        .background(Capsule(style: .continuous).fill(tint.opacity(AgentFlowOpacity.tintBg)))
        .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(AgentFlowOpacity.tintBorder), lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("상태 \(rawLabel ?? state.localizedLabelKo)")
    }
}

public struct StatusPill: View {
    @Environment(\.colorScheme) private var colorScheme
    private let text: String
    private let tone: StatusTone

    public init(text: String, tone: StatusTone) {
        self.text = text
        self.tone = tone
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let tint = palette.color(for: tone)
        let textColor = palette.badgeTextColor(for: tone, isDark: isDark)
        Text(text)
            .font(AgentFlowFont.xxs.weight(.semibold))
            .foregroundStyle(textColor)
            .lineLimit(1)
            .fixedSize()
            .padding(.horizontal, AgentFlowLegacySpace.v9)
            .padding(.vertical, AgentFlowLegacySpace.v3)
            .background(Capsule(style: .continuous).fill(tint.opacity(AgentFlowOpacity.tintBg)))
            .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(AgentFlowOpacity.tintBorder), lineWidth: AgentFlowBorder.hairline))
    }
}

/// waiting.kind chip. A provider backoff chip carries the resume time.
public struct WaitingKindChip: View {
    @Environment(\.colorScheme) private var colorScheme
    private let kind: WaitingKind
    private let resumeAt: String?

    public init(kind: WaitingKind, resumeAt: String? = nil) {
        self.kind = kind
        self.resumeAt = resumeAt
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let tint = palette.color(for: kind.tone)
        let textColor = palette.badgeTextColor(for: kind.tone, isDark: isDark)
        HStack(spacing: AgentFlowLegacySpace.v5) {
            DsGlyphView(kind.glyph, size: AgentFlowComponentSize.iconSm, color: tint)
            Text(kind.labelKo)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(textColor)
                .lineLimit(1)
                .fixedSize()
            if let resumeAt {
                Text(resumeAt)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg3)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2_5)
        .padding(.vertical, AgentFlowSpace.u1)
        .background(Capsule(style: .continuous).fill(tint.opacity(0.13)))
        .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.26), lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("대기 사유 \(kind.labelKo)")
    }
}

/// Mono tag such as `approval` or `run_failed`.
public struct KindTag: View {
    @Environment(\.colorScheme) private var colorScheme
    private let text: String

    public init(_ text: String) {
        self.text = text
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xs, style: .continuous)
        Text(text)
            .font(AgentFlowFont.monoXxs)
            .foregroundStyle(palette.fg2)
            .padding(.horizontal, AgentFlowLegacySpace.v9)
            .padding(.vertical, AgentFlowLegacySpace.v5)
            .background(shape.fill(palette.sunk))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

/// Selectable filter chip (보드 필터, 알림함 필터, Unified/Split). 44pt tall hit area.
public struct FilterChip: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let title: String
    private let count: Int?
    private let glyph: DsGlyph?
    private let isSelected: Bool
    private let action: () -> Void

    public init(title: String, count: Int? = nil, glyph: DsGlyph? = nil, isSelected: Bool, action: @escaping () -> Void) {
        self.title = title
        self.count = count
        self.glyph = glyph
        self.isSelected = isSelected
        self.action = action
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button {
            withAnimation(reduceMotion ? nil : AgentFlowMotion.spring) {
                action()
            }
        } label: {
            HStack(spacing: AgentFlowLegacySpace.v5) {
                if let glyph {
                    DsGlyphView(glyph, size: AgentFlowComponentSize.iconSm)
                }
                Text(count.map { "\(title) \($0)" } ?? title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
            }
            .foregroundStyle(isSelected ? palette.accentTintInk : palette.fg2)
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: 34)
            .background(Capsule(style: .continuous).fill(isSelected ? palette.accentTint : palette.s1))
            .overlay {
                if !isSelected {
                    TopHighlightOverlay(cornerRadius: AgentFlowRadius.pill, color: palette.hl)
                }
            }
            .overlay(Capsule(style: .continuous).strokeBorder(isSelected ? Color.clear : palette.line, lineWidth: AgentFlowBorder.hairline))
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: isSelected)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

public struct ExitCodeBadge: View {
    @Environment(\.colorScheme) private var colorScheme
    private let exitCode: AfExitCode

    public init(exitCode: AfExitCode) {
        self.exitCode = exitCode
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tint = palette.color(for: exitCode.tone)
        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
            Text("\(exitCode.rawValue)")
                .font(AgentFlowFont.monoSmall.weight(.bold))
                .foregroundStyle(tint)
                .frame(minWidth: 26, minHeight: 22)
                .background(Capsule(style: .continuous).fill(tint.opacity(0.16)))
                .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.4), lineWidth: AgentFlowBorder.hairline))
            Text(exitCode.summaryKo)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

public struct RefusalNoticeBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.hidesRefusalNotices) private var isHidden
    private let title: String
    private let detail: String
    private let onDismiss: (() -> Void)?

    public init(title: String, detail: String, onDismiss: (() -> Void)? = nil) {
        self.title = title
        self.detail = detail
        self.onDismiss = onDismiss
    }

    public var body: some View {
        if !isHidden {
            notice
        }
    }

    private var notice: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
            Image(systemName: "exclamationmark.triangle")
                .foregroundStyle(palette.failed)
                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v3) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(palette.fg)
                Text(detail)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: AgentFlowLegacyTypeSize.v11, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("닫기")
            }
        }
        .padding(.horizontal, AgentFlowLegacySpace.v13)
        .padding(.vertical, AgentFlowLegacySpace.v11)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed.opacity(0.11)))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.failed.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
    }
}

/// Neutral inline notice (needs-colour variants for warnings, done for success).
public struct InlineNotice: View {
    @Environment(\.colorScheme) private var colorScheme
    private let tone: StatusTone
    private let icon: String
    private let title: String
    private let detail: String?

    public init(tone: StatusTone = .needs, icon: String = "exclamationmark.shield", title: String, detail: String? = nil) {
        self.tone = tone
        self.icon = icon
        self.title = title
        self.detail = detail
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let tint = palette.color(for: tone)
        HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
            Image(systemName: icon)
                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                .foregroundStyle(tint)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.bold))
                    .foregroundStyle(palette.fg)
                if let detail {
                    Text(detail)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, AgentFlowLegacySpace.v13)
        .padding(.vertical, AgentFlowLegacySpace.v11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(tint.opacity(0.11)))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(tint.opacity(0.32), lineWidth: AgentFlowBorder.hairline))
    }
}

/// What a server-confirmed button shows. Nothing is displayed as done before the server says so.
public enum ResultButtonPhase: Sendable, Equatable {
    case idle
    case working(String)
    case accepted
    case awaitingSnapshot
    case refused(code: String)
}

/// Primary action whose label follows the real request phase (no optimistic display).
public struct ResultButton: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let systemImage: String?
    private let phase: ResultButtonPhase
    private let action: () -> Void

    public init(title: String, systemImage: String? = nil, phase: ResultButtonPhase, action: @escaping () -> Void) {
        self.title = title
        self.systemImage = systemImage
        self.phase = phase
        self.action = action
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        switch phase {
        case .idle:
            Button(action: action) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    if let systemImage { Image(systemName: systemImage) }
                    Text(title)
                }
                .frame(maxWidth: .infinity)
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
        case .working(let label):
            statusRow(icon: nil, text: label, tint: palette.fg2, palette: palette, spinner: true)
        case .accepted:
            statusRow(icon: "checkmark", text: "접수됨", tint: palette.done, palette: palette, spinner: false)
        case .awaitingSnapshot:
            statusRow(icon: "hourglass", text: "다음 스냅샷 대기", tint: palette.fg2, palette: palette, spinner: false)
        case .refused(let code):
            HStack(spacing: AgentFlowSpace.u2) {
                Button(action: action) {
                    Text(title).frame(maxWidth: .infinity)
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                Text(code)
                    .font(AgentFlowFont.monoSmall.weight(.semibold))
                    .foregroundStyle(palette.refusal)
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .frame(minHeight: 44)
                    .background(Capsule(style: .continuous).fill(palette.refusal.opacity(0.14)))
                    .overlay(Capsule(style: .continuous).strokeBorder(palette.refusal.opacity(0.4), lineWidth: AgentFlowBorder.hairline))
            }
        }
    }

    private func statusRow(icon: String?, text: String, tint: Color, palette: AgentFlowPalette, spinner: Bool) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            if spinner {
                ProgressView().controlSize(.small)
            } else if let icon {
                Image(systemName: icon).font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold)).foregroundStyle(tint)
            }
            Text(text)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
        }
        .frame(maxWidth: .infinity, minHeight: 44)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s1))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .combine)
    }
}

public struct AgentFlowTabLayout: Equatable, Sendable {
    public static let phone = AgentFlowTabLayout(isTablet: false, width: .zero)
    public let destinations: [AppTab]
    public let projectListWidth: CGFloat?

    public init(isTablet: Bool, width: CGFloat) {
        projectListWidth = isTablet && width >= AgentFlowLayout.projectSplitMinWidth
            ? AgentFlowLayout.projectListWidth : nil
        let primary: [AppTab] = [.home, .confirmations, .projects]
        destinations = isTablet && width >= AgentFlowLayout.tabletMinWidth ? primary + [.bots] : primary
    }

    @MainActor
    public init(windowWidth: CGFloat) {
        #if os(iOS)
        self.init(isTablet: UIDevice.current.userInterfaceIdiom == .pad, width: windowWidth)
        #else
        self = .phone
        #endif
    }

    public func selectedTab(for route: AppTab) -> AppTab {
        destinations.contains(route) ? route : .home
    }
}

public struct AgentFlowTabBar: View {
    public static let items = AgentFlowTabLayout.phone.destinations

    private let layout: AgentFlowTabLayout
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let selection: AppTab
    private let confirmationsBadgeCount: Int
    private let onSelect: (AppTab) -> Void

    public init(
        selection: AppTab,
        layout: AgentFlowTabLayout = .phone,
        confirmationsBadgeCount: Int = 0,
        onSelect: @escaping (AppTab) -> Void
    ) {
        self.layout = layout
        self.selection = layout.selectedTab(for: selection)
        self.confirmationsBadgeCount = confirmationsBadgeCount
        self.onSelect = onSelect
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let isDark = colorScheme == .dark
        let shadowColor = AgentFlowElevation.lift1.shadowColor(isDark: isDark)
        let shadowRadius = AgentFlowElevation.lift1.shadowRadius(isDark: isDark)
        let shadowY = AgentFlowElevation.lift1.shadowY()

        HStack(spacing: AgentFlowLayout.tabBarItemGap) {
            ForEach(layout.destinations, id: \.self) { tab in
                let title = tab.navigationTitle
                let selected = tab == selection
                let badgeCount = tab == .confirmations ? confirmationsBadgeCount : 0
                Button {
                    withAnimation(reduceMotion ? nil : AgentFlowMotion.spring) {
                        onSelect(tab)
                    }
                } label: {
                    VStack(spacing: AgentFlowLegacySpace.v3) {
                        ZStack(alignment: .topTrailing) {
                            DsGlyphView(tab.glyph, size: AgentFlowComponentSize.iconLg, color: selected ? palette.tileFg : palette.fg3)
                            if badgeCount > 0 {
                                Text(badgeCount > 99 ? "99+" : "\(badgeCount)")
                                    .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .bold))
                                    .foregroundStyle(palette.emberInk)
                                    .lineLimit(1)
                                    .fixedSize(horizontal: true, vertical: true)
                                    .padding(.horizontal, AgentFlowLegacySpace.v4_5)
                                    .padding(.vertical, AgentFlowLegacySpace.v1)
                                    .background(Capsule(style: .continuous).fill(palette.needs))
                                    .offset(x: 11, y: -5)
                            }
                        }
                        Text(title)
                            .font(.system(size: AgentFlowTypeSize.xxxs, weight: selected ? .semibold : .medium))
                            .foregroundStyle(selected ? palette.tileFg : palette.fg3)
                            .lineLimit(1)
                            .minimumScaleFactor(0.85)
                            .fixedSize(horizontal: true, vertical: true)
                    }
                    .frame(maxWidth: .infinity, minHeight: AgentFlowLayout.tabBarItemHeight)
                    .background(
                        Capsule(style: .continuous)
                            .fill(selected ? palette.tileBg : Color.clear)
                    )
                    .overlay {
                        if selected {
                            Capsule(style: .continuous).strokeBorder(palette.ring, lineWidth: AgentFlowBorder.hairline)
                        }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: selected)
                .accessibilityIdentifier("main-tab-\(tab.rawValue)")
                .accessibilityLabel(badgeCount > 0 ? "\(title), \(badgeCount)건" : title)
                .accessibilityAddTraits(selected ? .isSelected : [])
            }
        }
        .padding(AgentFlowLayout.tabBarInset)
        .background(
            Capsule(style: .continuous)
                .fill(palette.s2.shadow(.drop(color: shadowColor, radius: shadowRadius, x: 0, y: shadowY)))
        )
        .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        .padding(.horizontal, AgentFlowLayout.tabBarHorizontalMargin)
        .padding(.top, AgentFlowLayout.tabBarTopPadding)
        .padding(.bottom, AgentFlowLayout.tabBarBottomPadding)
    }
}

public struct SummarizedBotToolActivity: Identifiable, Sendable, Equatable {
    public let id: String
    public let activity: BotToolActivity
    public let count: Int

    public init(activity: BotToolActivity, count: Int) {
        self.id = "\(activity.kind.rawValue):\(activity.name.lowercased())"
        self.activity = activity
        self.count = count
    }
}

public struct BotToolActivityStrip: View {
    @Environment(\.colorScheme) private var colorScheme
    private let activities: [BotToolActivity]

    public init(activities: [BotToolActivity]) {
        self.activities = activities
    }

    public static func summarize(_ activities: [BotToolActivity]) -> [SummarizedBotToolActivity] {
        guard !activities.isEmpty else { return [] }
        var keysWithDetail = Set<String>()
        for item in activities {
            let trimmedDetail = item.detail?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !trimmedDetail.isEmpty {
                keysWithDetail.insert("\(item.kind.rawValue):\(item.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())")
            }
        }
        var order: [String] = []
        var grouped: [String: (BotToolActivity, Int)] = [:]
        for item in activities {
            let key = "\(item.kind.rawValue):\(item.name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())"
            let trimmedDetail = item.detail?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if trimmedDetail.isEmpty && keysWithDetail.contains(key) {
                continue
            }
            if let existing = grouped[key] {
                grouped[key] = (existing.0, existing.1 + 1)
            } else {
                order.append(key)
                grouped[key] = (item, 1)
            }
        }
        return order.compactMap { key in
            guard let pair = grouped[key] else { return nil }
            return SummarizedBotToolActivity(activity: pair.0, count: pair.1)
        }
    }

    public var body: some View {
        let summarized = Self.summarize(activities)
        if !summarized.isEmpty {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let isDark = colorScheme == .dark
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                ForEach(summarized) { entry in
                    let tone = Self.tone(for: entry.activity.kind)
                    let tint = palette.color(for: tone)
                    let textColor = palette.badgeTextColor(for: tone, isDark: isDark)
                    HStack(spacing: AgentFlowSpace.u1) {
                        Image(systemName: Self.symbolName(for: entry.activity.kind))
                            .font(.system(size: AgentFlowLegacyTypeSize.v10, weight: .semibold))
                            .foregroundStyle(tint)
                        Text(Self.pillText(for: entry))
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(textColor)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowLegacySpace.v3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.14)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.28), lineWidth: AgentFlowBorder.hairline))
                }
            }
        }
    }

    private static func tone(for kind: BotToolActivityKind) -> StatusTone {
        switch kind {
        case .skill: return .sealed
        case .bot: return .human
        case .tool: return .idle
        }
    }

    private static func symbolName(for kind: BotToolActivityKind) -> String {
        switch kind {
        case .skill: return "sparkles"
        case .bot: return "person.2"
        case .tool: return "wrench.and.screwdriver"
        }
    }

    private static func pillText(for entry: SummarizedBotToolActivity) -> String {
        let base = entry.activity.displayLabelKo
        if entry.count > 1 {
            return "\(base) ×\(entry.count)"
        }
        if entry.activity.kind == .tool {
            return base
        }
        guard let detail = entry.activity.detail,
              !detail.isEmpty,
              detail.caseInsensitiveCompare(entry.activity.name) != .orderedSame else {
            return base
        }
        return "\(base) · \(detail)"
    }
}
