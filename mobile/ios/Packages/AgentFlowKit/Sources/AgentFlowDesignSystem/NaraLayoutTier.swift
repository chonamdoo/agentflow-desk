import CoreGraphics
import SwiftUI

public enum NaraLayoutTier: Int, Comparable, CaseIterable, Sendable, Equatable {
    case phone = 0
    case narrow = 1
    case medium = 2
    case wide = 3

    public static let phoneWidthLimit: CGFloat = 600
    public static let mediumMinWidth: CGFloat = 860
    public static let wideMinWidth: CGFloat = 1180
    public static let mediumSidebarBreakpoint: CGFloat = 1024
    public static let compactLandscapeMaxHeight: CGFloat = 380
    public static let shortViewportMaxHeight: CGFloat = 480
    public static let sidebarNarrowWidth: CGFloat = 216
    public static let sidebarWideWidth: CGFloat = 248
    public static let rightPanelWidth: CGFloat = 400
    public static let rightPanelWideLiveWidth: CGFloat = 560
    public static let rightPanelOverlayMaxWidth: CGFloat = 400
    public static let rightPanelOverlayWideLiveWidth: CGFloat = 480
    public static let drawerMaxWidth: CGFloat = 304
    public static let narrowOverlayMargin: CGFloat = 56

    public static func < (lhs: NaraLayoutTier, rhs: NaraLayoutTier) -> Bool {
        lhs.rawValue < rhs.rawValue
    }

    public static func isCompactLandscape(
        height: CGFloat,
        isVerticalSizeCompact: Bool = false
    ) -> Bool {
        _ = isVerticalSizeCompact
        return height > 0 && height <= compactLandscapeMaxHeight
    }

    public static func isShortViewport(
        height: CGFloat,
        isVerticalSizeCompact: Bool = false
    ) -> Bool {
        isVerticalSizeCompact || (height > 0 && height < shortViewportMaxHeight)
    }

    public static func resolve(width: CGFloat) -> NaraLayoutTier {
        if width >= wideMinWidth { return .wide }
        if width >= mediumMinWidth { return .medium }
        if width >= phoneWidthLimit { return .narrow }
        return .phone
    }

    public static func resolve(
        width: CGFloat,
        height: CGFloat,
        isVerticalSizeCompact: Bool = false
    ) -> NaraLayoutTier {
        if isShortViewport(height: height, isVerticalSizeCompact: isVerticalSizeCompact) {
            return .phone
        }
        return resolve(width: width)
    }

    public var columnCount: Int {
        switch self {
        case .phone, .narrow: return 1
        case .medium: return 2
        case .wide: return 3
        }
    }

    public var showsPersistentSidebar: Bool {
        self == .medium || self == .wide
    }

    public var showsBottomTabs: Bool {
        self == .phone
    }

    public var docksRightPanelInline: Bool {
        self == .wide
    }

    public func sidebarWidth(containerWidth: CGFloat) -> CGFloat? {
        switch self {
        case .phone, .narrow:
            return nil
        case .medium:
            return containerWidth >= Self.mediumSidebarBreakpoint ? Self.sidebarWideWidth : Self.sidebarNarrowWidth
        case .wide:
            return Self.sidebarWideWidth
        }
    }

    public func rightPanelWidth(containerWidth: CGFloat, isWideLive: Bool = false) -> CGFloat {
        switch self {
        case .wide:
            return isWideLive ? Self.rightPanelWideLiveWidth : Self.rightPanelWidth
        case .medium:
            let cap = isWideLive ? Self.rightPanelOverlayWideLiveWidth : Self.rightPanelOverlayMaxWidth
            return min(containerWidth * 0.6, cap)
        case .narrow:
            return min(Self.rightPanelOverlayMaxWidth, max(0, containerWidth - Self.narrowOverlayMargin))
        case .phone:
            return containerWidth
        }
    }
}

public struct NaraLayoutFoldState: Equatable, Sendable {
    public private(set) var tier: NaraLayoutTier
    public private(set) var widthTier: NaraLayoutTier
    public private(set) var isCompactLandscape: Bool
    public private(set) var activeRightPanel: String?
    public private(set) var savedRightPanel: String?
    public private(set) var isLeftDrawerOpen: Bool
    public private(set) var isOverviewOpen: Bool
    private var hasSeenResize = false

    public init(
        width: CGFloat = 0,
        height: CGFloat = 900,
        isVerticalSizeCompact: Bool = false,
        activeRightPanel: String? = nil,
        isOverviewOpen: Bool? = nil
    ) {
        let widthTier = NaraLayoutTier.resolve(width: width)
        let compact = NaraLayoutTier.isCompactLandscape(height: height, isVerticalSizeCompact: isVerticalSizeCompact)
        let effective = NaraLayoutTier.resolve(width: width, height: height, isVerticalSizeCompact: isVerticalSizeCompact)
        self.widthTier = widthTier
        self.tier = effective
        self.isCompactLandscape = compact
        self.activeRightPanel = activeRightPanel
        self.savedRightPanel = nil
        self.isLeftDrawerOpen = false
        self.isOverviewOpen = isOverviewOpen ?? (effective == .wide)
    }

    public var showsBottomTabs: Bool {
        tier == .phone
    }

    public func showsBottomTabs(hasExpandedAskOrQuestion: Bool) -> Bool {
        tier == .phone && !(isCompactLandscape && hasExpandedAskOrQuestion)
    }

    public var effectiveRightPanelId: String? {
        activeRightPanel ?? (isOverviewOpen ? "overview" : nil)
    }

    public var hidesAuxChrome: Bool {
        isCompactLandscape
    }

    public mutating func resize(
        width: CGFloat,
        height: CGFloat,
        isVerticalSizeCompact: Bool = false,
        isOnChat: Bool = true
    ) {
        let nextWidthTier = NaraLayoutTier.resolve(width: width)
        let nextCompact = NaraLayoutTier.isCompactLandscape(height: height, isVerticalSizeCompact: isVerticalSizeCompact)
        let nextTier = NaraLayoutTier.resolve(width: width, height: height, isVerticalSizeCompact: isVerticalSizeCompact)
        let previousWidthTier = widthTier
        let previousTier = tier
        let wasPhone = previousTier == .phone
        let isPhone = nextTier == .phone

        if !hasSeenResize {
            hasSeenResize = true
            widthTier = nextWidthTier
            tier = nextTier
            isCompactLandscape = nextCompact
            if nextTier == .wide && activeRightPanel == nil {
                isOverviewOpen = true
            } else if nextTier != .wide {
                isOverviewOpen = false
            }
            return
        }

        if nextWidthTier != previousWidthTier {
            isLeftDrawerOpen = false
            if !(wasPhone && isPhone) {
                if nextWidthTier < previousWidthTier {
                    if let current = activeRightPanel {
                        savedRightPanel = current
                        activeRightPanel = nil
                    }
                    isOverviewOpen = false
                }
            }
        }

        if isPhone && !wasPhone {
            if let current = activeRightPanel {
                savedRightPanel = current
                activeRightPanel = nil
            }
            isOverviewOpen = false
        }

        if nextTier == .wide && !isPhone && isOnChat {
            if let saved = savedRightPanel, activeRightPanel == nil {
                activeRightPanel = saved
                savedRightPanel = nil
                isOverviewOpen = false
            } else if previousTier != .wide && activeRightPanel == nil {
                isOverviewOpen = true
            }
        }

        widthTier = nextWidthTier
        tier = nextTier
        isCompactLandscape = nextCompact
    }

    public mutating func openRightPanel(_ id: String) {
        savedRightPanel = nil
        activeRightPanel = id
        isOverviewOpen = false
    }

    public mutating func toggleRightPanel(_ id: String) {
        savedRightPanel = nil
        if activeRightPanel == id {
            activeRightPanel = nil
        } else {
            activeRightPanel = id
            isOverviewOpen = false
        }
    }

    public mutating func closeRightPanel() {
        savedRightPanel = nil
        activeRightPanel = nil
        isOverviewOpen = false
    }

    public mutating func toggleOverview() {
        if activeRightPanel != nil {
            savedRightPanel = nil
            activeRightPanel = nil
            isOverviewOpen = true
        } else {
            isOverviewOpen.toggle()
        }
    }

    public mutating func setLeftDrawerOpen(_ open: Bool) {
        isLeftDrawerOpen = open
    }

    public mutating func toggleLeftDrawer() {
        isLeftDrawerOpen.toggle()
    }

    public mutating func didChangeConversation() {
        savedRightPanel = nil
        if tier != .wide {
            activeRightPanel = nil
            isOverviewOpen = false
        }
        isLeftDrawerOpen = false
    }
}

public struct NaraViewportKey: Equatable, Sendable {
    public let width: CGFloat
    public let height: CGFloat
    public let isVerticalSizeCompact: Bool

    public init(width: CGFloat, height: CGFloat, isVerticalSizeCompact: Bool = false) {
        self.width = width
        self.height = height
        self.isVerticalSizeCompact = isVerticalSizeCompact
    }

    public static func preferredSize(ignoringKeyboard: CGSize, fallback: CGSize) -> CGSize {
        if ignoringKeyboard.width > 0 && ignoringKeyboard.height > 0 {
            return ignoringKeyboard
        }
        return fallback
    }
}

private struct NaraLayoutTierKey: EnvironmentKey {
    static let defaultValue: NaraLayoutTier = .phone
}

private struct NaraIsCompactLandscapeKey: EnvironmentKey {
    static let defaultValue: Bool = false
}

public extension EnvironmentValues {
    var naraLayoutTier: NaraLayoutTier {
        get { self[NaraLayoutTierKey.self] }
        set { self[NaraLayoutTierKey.self] = newValue }
    }

    var naraIsCompactLandscape: Bool {
        get { self[NaraIsCompactLandscapeKey.self] }
        set { self[NaraIsCompactLandscapeKey.self] = newValue }
    }
}

public struct NaraExpandedQuestionDockPreferenceKey: PreferenceKey {
    public static let defaultValue = false

    public static func reduce(value: inout Bool, nextValue: () -> Bool) {
        value = value || nextValue()
    }
}
