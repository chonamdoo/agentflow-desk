import AgentFlowDomain
import Observation
import SwiftUI

public enum TurnJumpScope: Sendable, Equatable, Hashable {
    case session(String)
    case bot(String)
    case room(String)

    public var storageKey: String {
        switch self {
        case .session(let id):
            return "session:\(id)"
        case .bot(let id):
            return "bot:\(id)"
        case .room(let id):
            return "room:\(id)"
        }
    }

    public var rawId: String {
        switch self {
        case .session(let id), .bot(let id), .room(let id):
            return id
        }
    }
}

public struct TurnJumpRailItem: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let turnIndex: Int
    public let preview: String
    public let speakerLabel: String
    public let timestamp: Date?
    public let isBookmarked: Bool
    public let hasError: Bool

    public init(
        id: String,
        turnIndex: Int,
        preview: String,
        speakerLabel: String,
        timestamp: Date? = nil,
        isBookmarked: Bool = false,
        hasError: Bool = false
    ) {
        self.id = id
        self.turnIndex = turnIndex
        self.preview = preview
        self.speakerLabel = speakerLabel
        self.timestamp = timestamp
        self.isBookmarked = isBookmarked
        self.hasError = hasError
    }

    public func withBookmarked(_ bookmarked: Bool) -> TurnJumpRailItem {
        TurnJumpRailItem(
            id: id,
            turnIndex: turnIndex,
            preview: preview,
            speakerLabel: speakerLabel,
            timestamp: timestamp,
            isBookmarked: bookmarked,
            hasError: hasError
        )
    }

    public static func fromSessionMessages(
        _ messages: [ProjectSessionMessage],
        assistantLabel: String = "에이전트",
        bookmarkedIds: Set<String> = []
    ) -> [TurnJumpRailItem] {
        var result: [TurnJumpRailItem] = []
        result.reserveCapacity(messages.count)
        for message in messages {
            let preview = TurnJumpRailNavigation.sanitizedPreview(message.content)
            guard !preview.isEmpty else { continue }
            let speakerLabel: String
            switch message.role {
            case .user:
                speakerLabel = "나"
            case .assistant:
                speakerLabel = assistantLabel
            case .system:
                speakerLabel = "시스템"
            case .tool:
                speakerLabel = "도구"
            }
            result.append(
                TurnJumpRailItem(
                    id: message.id,
                    turnIndex: result.count,
                    preview: preview,
                    speakerLabel: speakerLabel,
                    timestamp: message.createdAt,
                    isBookmarked: bookmarkedIds.contains(message.id),
                    hasError: message.isError
                )
            )
        }
        return result
    }

    public static func fromBotMessages(
        _ messages: [BotChatMessage],
        botName: String,
        bookmarkedIds: Set<String> = []
    ) -> [TurnJumpRailItem] {
        var result: [TurnJumpRailItem] = []
        result.reserveCapacity(messages.count)
        let resolvedBotName = botName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "봇" : botName
        for message in messages {
            let preview = TurnJumpRailNavigation.sanitizedPreview(message.content)
            guard !preview.isEmpty else { continue }
            let speakerLabel: String
            switch message.role {
            case .user:
                speakerLabel = "나"
            case .assistant:
                speakerLabel = resolvedBotName
            case .system:
                speakerLabel = "시스템"
            case .tool:
                speakerLabel = "도구"
            }
            let hasError = message.phase == .failed || message.statusCode?.lowercased() == "failed"
            result.append(
                TurnJumpRailItem(
                    id: message.messageId,
                    turnIndex: result.count,
                    preview: preview,
                    speakerLabel: speakerLabel,
                    timestamp: message.createdAt,
                    isBookmarked: bookmarkedIds.contains(message.messageId),
                    hasError: hasError
                )
            )
        }
        return result
    }

    public static func fromRoomMessages(
        _ messages: [RoomMessage],
        speakerName: (RoomMessage) -> String,
        bookmarkedIds: Set<String> = []
    ) -> [TurnJumpRailItem] {
        var result: [TurnJumpRailItem] = []
        result.reserveCapacity(messages.count)
        for message in messages {
            guard !message.isPassSignal else { continue }
            let preview = TurnJumpRailNavigation.sanitizedPreview(message.content)
            guard !preview.isEmpty else { continue }
            let speakerLabel: String
            switch message.senderRole {
            case .user:
                speakerLabel = "나"
            case .system:
                speakerLabel = "시스템"
            case .assistant, .unknown:
                let resolved = speakerName(message).trimmingCharacters(in: .whitespacesAndNewlines)
                speakerLabel = resolved.isEmpty ? "봇" : resolved
            }
            result.append(
                TurnJumpRailItem(
                    id: message.messageId,
                    turnIndex: result.count,
                    preview: preview,
                    speakerLabel: speakerLabel,
                    timestamp: message.createdAt,
                    isBookmarked: bookmarkedIds.contains(message.messageId),
                    hasError: message.isFailed
                )
            )
        }
        return result
    }
}

public enum TurnJumpRailNavigation {
    public static let defaultPreviewLimit = 96
    public static let defaultMaxTicks = 24

    public static func sanitizedPreview(_ raw: String, maxChars: Int = defaultPreviewLimit) -> String {
        guard maxChars > 0 else { return "" }
        var output = ""
        output.reserveCapacity(min(raw.count, maxChars + 1))
        var previousWasWhitespace = true
        var count = 0
        var truncated = false
        for scalar in raw.unicodeScalars {
            if CharacterSet.controlCharacters.contains(scalar) && scalar != "\n" && scalar != "\r" && scalar != "\t" {
                continue
            }
            if CharacterSet.whitespacesAndNewlines.contains(scalar) {
                if !previousWasWhitespace {
                    if count + 1 >= maxChars {
                        truncated = true
                        break
                    }
                    output.append(" ")
                    count += 1
                    previousWasWhitespace = true
                }
                continue
            }
            if count >= maxChars {
                truncated = true
                break
            }
            output.unicodeScalars.append(scalar)
            count += 1
            previousWasWhitespace = false
        }
        let trimmed = output.trimmingCharacters(in: .whitespacesAndNewlines)
        if truncated && !trimmed.isEmpty {
            return trimmed + "…"
        }
        return trimmed
    }

    public static func filteredItems(
        _ items: [TurnJumpRailItem],
        bookmarkedOnly: Bool
    ) -> [TurnJumpRailItem] {
        guard bookmarkedOnly else { return items }
        return items.filter(\.isBookmarked)
    }

    public static func stepTarget(
        in items: [TurnJumpRailItem],
        currentId: String?,
        delta: Int,
        bookmarkedOnly: Bool = false
    ) -> TurnJumpRailItem? {
        let candidates = filteredItems(items, bookmarkedOnly: bookmarkedOnly)
        guard !candidates.isEmpty, delta != 0 else { return nil }
        guard let currentId else {
            return delta > 0 ? candidates.first : candidates.last
        }
        if let currentIndex = candidates.firstIndex(where: { $0.id == currentId }) {
            let targetIndex = min(max(0, currentIndex + delta), candidates.count - 1)
            return candidates[targetIndex]
        }
        if let fullCurrentIndex = items.firstIndex(where: { $0.id == currentId }) {
            let currentTurnIndex = items[fullCurrentIndex].turnIndex
            if delta > 0 {
                return candidates.first(where: { $0.turnIndex > currentTurnIndex })
            }
            return candidates.last(where: { $0.turnIndex < currentTurnIndex })
        }
        return delta > 0 ? candidates.first : candidates.last
    }

    public static func canStep(
        in items: [TurnJumpRailItem],
        currentId: String?,
        delta: Int,
        bookmarkedOnly: Bool = false
    ) -> Bool {
        let candidates = filteredItems(items, bookmarkedOnly: bookmarkedOnly)
        guard !candidates.isEmpty, delta != 0 else { return false }
        guard let currentId else {
            return true
        }
        if let currentIndex = candidates.firstIndex(where: { $0.id == currentId }) {
            return delta < 0 ? currentIndex > 0 : currentIndex < candidates.count - 1
        }
        if let fullCurrentIndex = items.firstIndex(where: { $0.id == currentId }) {
            let currentTurnIndex = items[fullCurrentIndex].turnIndex
            if delta > 0 {
                return candidates.contains(where: { $0.turnIndex > currentTurnIndex })
            }
            return candidates.contains(where: { $0.turnIndex < currentTurnIndex })
        }
        return true
    }

    public static func itemIndex(for normalizedY: CGFloat, count: Int) -> Int {
        guard count > 0 else { return 0 }
        let clamped = min(max(0, normalizedY), 1)
        let raw = Int((clamped * CGFloat(count)).rounded(.down))
        return min(max(0, raw), count - 1)
    }

    public static func sampledItemIndex(for normalizedY: CGFloat, tickIndices: [Int]) -> Int? {
        guard !tickIndices.isEmpty else { return nil }
        let slot = itemIndex(for: normalizedY, count: tickIndices.count)
        return tickIndices[slot]
    }

    public static func displayTickIndices(totalCount: Int, maxTicks: Int = defaultMaxTicks) -> [Int] {
        guard totalCount > 0, maxTicks > 0 else { return [] }
        if totalCount <= maxTicks {
            return Array(0..<totalCount)
        }
        if maxTicks == 1 {
            return [0]
        }
        var indices: [Int] = []
        indices.reserveCapacity(maxTicks)
        for step in 0..<maxTicks {
            let raw = (Double(step) * Double(totalCount - 1)) / Double(maxTicks - 1)
            let index = Int(raw.rounded())
            if indices.last != index {
                indices.append(index)
            }
        }
        return indices
    }
}

@MainActor
@Observable
public final class TurnJumpBookmarkStore {
    public static let defaultStorageKey = "agentflow.turnJumpBookmarks.v1"
    public static let defaultMaxEntriesPerScope = 64
    public static let defaultMaxTotalEntries = 512
    public static let shared = TurnJumpBookmarkStore()

    private struct StoredOwner: Codable, Equatable {
        let profileId: String
        let environmentId: String?
    }

    private struct StoredEntry: Codable, Equatable {
        let scopeKey: String
        let turnId: String
    }

    private struct StoredPayload: Codable, Equatable {
        let owner: StoredOwner?
        let entries: [StoredEntry]
    }

    private let userDefaults: UserDefaults
    private let storageKey: String
    public let maxEntriesPerScope: Int
    public let maxTotalEntries: Int

    private var owner: StoredOwner?
    private var entries: [StoredEntry] = []
    public private(set) var revision: UInt64 = 0

    public init(
        userDefaults: UserDefaults = .standard,
        storageKey: String = TurnJumpBookmarkStore.defaultStorageKey,
        maxEntriesPerScope: Int = TurnJumpBookmarkStore.defaultMaxEntriesPerScope,
        maxTotalEntries: Int = TurnJumpBookmarkStore.defaultMaxTotalEntries
    ) {
        self.userDefaults = userDefaults
        self.storageKey = storageKey
        self.maxEntriesPerScope = max(1, maxEntriesPerScope)
        self.maxTotalEntries = max(1, maxTotalEntries)
        let payload = Self.loadPayload(from: userDefaults, storageKey: storageKey)
        self.owner = payload.owner
        self.entries = payload.entries
        enforceCaps()
    }

    public var totalCount: Int {
        entries.count
    }

    public func isBookmarked(scope: TurnJumpScope, turnId: String) -> Bool {
        let key = scope.storageKey
        return entries.contains { $0.scopeKey == key && $0.turnId == turnId }
    }

    public func bookmarkedIds(for scope: TurnJumpScope) -> Set<String> {
        let key = scope.storageKey
        return Set(entries.lazy.filter { $0.scopeKey == key }.map(\.turnId))
    }

    public func hasEntries(for scope: TurnJumpScope) -> Bool {
        let key = scope.storageKey
        return entries.contains { $0.scopeKey == key }
    }

    @discardableResult
    public func toggle(scope: TurnJumpScope, turnId: String) -> Bool {
        let next = !isBookmarked(scope: scope, turnId: turnId)
        setBookmarked(next, scope: scope, turnId: turnId)
        return next
    }

    public func setBookmarked(_ bookmarked: Bool, scope: TurnJumpScope, turnId: String) {
        let scopeKey = scope.storageKey
        guard !scope.rawId.isEmpty, !turnId.isEmpty else { return }
        entries.removeAll { $0.scopeKey == scopeKey && $0.turnId == turnId }
        if bookmarked {
            entries.append(StoredEntry(scopeKey: scopeKey, turnId: turnId))
            enforceCaps()
        }
        persist()
    }

    public func applyBookmarks(to items: [TurnJumpRailItem], scope: TurnJumpScope) -> [TurnJumpRailItem] {
        let ids = bookmarkedIds(for: scope)
        guard !ids.isEmpty else {
            return items.map { $0.isBookmarked ? $0.withBookmarked(false) : $0 }
        }
        return items.map { item in
            let marked = ids.contains(item.id)
            return item.isBookmarked == marked ? item : item.withBookmarked(marked)
        }
    }

    public func clear(scope: TurnJumpScope) {
        let scopeKey = scope.storageKey
        let before = entries.count
        entries.removeAll { $0.scopeKey == scopeKey }
        if entries.count != before {
            persist()
        } else {
            revision &+= 1
        }
    }

    public func syncHost(profileId: String, environmentId: String?) {
        let nextOwner = StoredOwner(profileId: profileId, environmentId: environmentId)
        if owner != nextOwner && (owner != nil || !entries.isEmpty) {
            clearAll()
        }
        owner = nextOwner
    }

    public func clearAll() {
        owner = nil
        entries.removeAll()
        userDefaults.removeObject(forKey: storageKey)
        revision &+= 1
    }

    public func handleAuthRevocation() {
        clearAll()
    }

    private func enforceCaps() {
        var countsByScope: [String: Int] = [:]
        var keptReversed: [StoredEntry] = []
        keptReversed.reserveCapacity(min(entries.count, maxTotalEntries))
        for entry in entries.reversed() {
            let currentScopeCount = countsByScope[entry.scopeKey, default: 0]
            if currentScopeCount >= maxEntriesPerScope {
                continue
            }
            if keptReversed.count >= maxTotalEntries {
                break
            }
            keptReversed.append(entry)
            countsByScope[entry.scopeKey] = currentScopeCount + 1
        }
        entries = keptReversed.reversed()
    }

    private func persist() {
        if entries.isEmpty {
            userDefaults.removeObject(forKey: storageKey)
        } else if let encoded = try? JSONEncoder().encode(StoredPayload(owner: owner, entries: entries)) {
            userDefaults.set(encoded, forKey: storageKey)
        }
        revision &+= 1
    }

    private static func loadPayload(from defaults: UserDefaults, storageKey: String) -> StoredPayload {
        guard let data = defaults.data(forKey: storageKey) else {
            return StoredPayload(owner: nil, entries: [])
        }
        if let payload = try? JSONDecoder().decode(StoredPayload.self, from: data) {
            return payload
        }
        if let decoded = try? JSONDecoder().decode([StoredEntry].self, from: data) {
            return StoredPayload(owner: nil, entries: decoded)
        }
        defaults.removeObject(forKey: storageKey)
        return StoredPayload(owner: nil, entries: [])
    }
}

public struct TurnJumpRail: View {
    public static let minimumTurnCount = 2
    public static let minimumBodyWidth: CGFloat = 792
    public static let minimumBodyHeight: CGFloat = 122

    public static func shouldShow(
        isTouchOnly: Bool,
        bodySize: CGSize,
        turnCount: Int
    ) -> Bool {
        !isTouchOnly
            && bodySize.width >= minimumBodyWidth
            && bodySize.height >= minimumBodyHeight
            && turnCount >= minimumTurnCount
    }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraLayoutTier) private var layoutTier
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    #if os(iOS)
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    #endif

    private let scope: TurnJumpScope
    private let rawItems: [TurnJumpRailItem]
    private let bookmarkStore: TurnJumpBookmarkStore
    private let isAuthRevoked: Bool
    private let isScopeRevoked: Bool
    private let bodySize: CGSize
    private let isTouchOnly: Bool
    private let onJump: (TurnJumpRailItem) -> Void

    @State private var activeId: String?
    @State private var draggingItemId: String?
    @State private var isPanelPresented = false
    @State private var bookmarkedOnly = false

    public init(
        scope: TurnJumpScope,
        items: [TurnJumpRailItem],
        bookmarkStore: TurnJumpBookmarkStore = .shared,
        isAuthRevoked: Bool = false,
        isScopeRevoked: Bool = false,
        bodySize: CGSize = .zero,
        isTouchOnly: Bool = TurnJumpRail.defaultIsTouchOnly,
        onJump: @escaping (TurnJumpRailItem) -> Void
    ) {
        self.scope = scope
        self.rawItems = items
        self.bookmarkStore = bookmarkStore
        self.isAuthRevoked = isAuthRevoked
        self.isScopeRevoked = isScopeRevoked
        self.bodySize = bodySize
        self.isTouchOnly = isTouchOnly
        self.onJump = onJump
    }

    public static var defaultIsTouchOnly: Bool {
        #if os(iOS)
        true
        #else
        false
        #endif
    }

    private var usesPopover: Bool {
        if layoutTier >= .medium {
            return true
        }
        #if os(iOS)
        return horizontalSizeClass == .regular
        #else
        return true
        #endif
    }

    private var effectiveItems: [TurnJumpRailItem] {
        _ = bookmarkStore.revision
        return bookmarkStore.applyBookmarks(to: rawItems, scope: scope)
    }

    private var isVisible: Bool {
        !isAuthRevoked
            && !isScopeRevoked
            && Self.shouldShow(
                isTouchOnly: isTouchOnly,
                bodySize: bodySize,
                turnCount: rawItems.count
            )
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let items = effectiveItems
        let currentId = draggingItemId ?? activeId ?? items.last?.id
        let previewItem = draggingItemId.flatMap { id in items.first(where: { $0.id == id }) }

        Group {
            if isVisible {
                HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                    railColumn(items: items, currentId: currentId, palette: palette)
                    if let previewItem {
                        previewCard(for: previewItem, totalCount: items.count, palette: palette)
                            .transition(.opacity)
                    }
                }
                .padding(.leading, AgentFlowSpace.u1)
                .animation(reduceMotion ? nil : .easeOut(duration: AgentFlowDuration.d1), value: draggingItemId)
                .accessibilityIdentifier("turn-jump-rail")
            }
        }
        .onChange(of: scope.storageKey) { _, _ in
            resetTransientState()
        }
        .onChange(of: isVisible) { _, visible in
            if !visible {
                resetTransientState()
            }
        }
        .onChange(of: isAuthRevoked, initial: true) { _, revoked in
            guard revoked else { return }
            resetTransientState()
            bookmarkStore.handleAuthRevocation()
        }
        .onChange(of: isScopeRevoked, initial: true) { _, revoked in
            guard revoked else { return }
            resetTransientState()
            bookmarkStore.clear(scope: scope)
        }
    }

    private func railColumn(
        items: [TurnJumpRailItem],
        currentId: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let tickIndices = TurnJumpRailNavigation.displayTickIndices(totalCount: items.count)
        let bookmarkCount = items.reduce(0) { $0 + ($1.isBookmarked ? 1 : 0) }
        let railButton = Button {
            isPanelPresented.toggle()
        } label: {
            Image(systemName: bookmarkCount > 0 ? "bookmark.fill" : "list.bullet")
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(bookmarkCount > 0 ? palette.needs : palette.fg2)
                .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                .background(
                    Circle()
                        .fill(palette.s1)
                )
                .overlay(
                    Circle()
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
        }
        .buttonStyle(.plain)
        .accessibilityLabel("대화 차례 목록 열기")
        .accessibilityIdentifier("turn-jump-rail-open")

        return VStack(spacing: AgentFlowSpace.u1_5) {
            if usesPopover {
                railButton
                    .popover(isPresented: $isPanelPresented, arrowEdge: .leading) {
                        panelContent(items: items, currentId: currentId, palette: palette)
                            .frame(minWidth: 280, idealWidth: 320, maxWidth: 340, minHeight: 280, maxHeight: 440)
                    }
            } else {
                railButton
                    .sheet(isPresented: $isPanelPresented) {
                        panelContent(items: items, currentId: currentId, palette: palette)
                            #if os(iOS)
                            .presentationDetents([.medium, .large])
                            .presentationDragIndicator(.visible)
                            #endif
                    }
            }

            tickTrack(items: items, tickIndices: tickIndices, currentId: currentId, palette: palette)
        }
        .padding(.vertical, AgentFlowSpace.u1_5)
        .padding(.horizontal, AgentFlowSpace.u1)
        .background(
            Capsule(style: .continuous)
                .fill(palette.s1)
        )
        .overlay(
            Capsule(style: .continuous)
                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
        )
    }

    private func tickTrack(
        items: [TurnJumpRailItem],
        tickIndices: [Int],
        currentId: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let trackHeight = CGFloat(max(44, min(220, tickIndices.count * 10)))
        return GeometryReader { geometry in
            let height = max(1, geometry.size.height)
            let cellHeight = tickIndices.isEmpty ? height : height / CGFloat(tickIndices.count)
            VStack(alignment: .trailing, spacing: 0) {
                ForEach(tickIndices, id: \.self) { index in
                    let item = items[index]
                    let isSelected = item.id == currentId
                    let isDragged = item.id == draggingItemId
                    HStack(spacing: AgentFlowSpace.u0_5) {
                        if item.isBookmarked {
                            Circle()
                                .fill(palette.needs)
                                .frame(width: 4, height: 4)
                        }
                        Capsule(style: .continuous)
                            .fill(tickColor(for: item, isSelected: isSelected || isDragged, palette: palette))
                            .frame(
                                width: tickWidth(for: item, isSelected: isSelected, isDragged: isDragged),
                                height: isDragged ? 3.5 : (isSelected ? 3 : 2)
                            )
                    }
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .frame(height: cellHeight)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        let normalized = value.location.y / height
                        if let index = TurnJumpRailNavigation.sampledItemIndex(for: normalized, tickIndices: tickIndices) {
                            draggingItemId = items[index].id
                        }
                    }
                    .onEnded { value in
                        let normalized = value.location.y / height
                        draggingItemId = nil
                        if let index = TurnJumpRailNavigation.sampledItemIndex(for: normalized, tickIndices: tickIndices) {
                            jump(to: items[index])
                        }
                    }
            )
        }
        .frame(width: 24, height: trackHeight)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("대화 차례 이동 레일")
        .accessibilityValue("\(items.count)개 차례")
    }

    private func tickColor(for item: TurnJumpRailItem, isSelected: Bool, palette: AgentFlowPalette) -> Color {
        if item.hasError {
            return palette.failed
        }
        if isSelected {
            return palette.action
        }
        if item.isBookmarked {
            return palette.needs
        }
        return palette.fg4.opacity(AgentFlowOpacity.muted)
    }

    private func tickWidth(for item: TurnJumpRailItem, isSelected: Bool, isDragged: Bool) -> CGFloat {
        if isDragged {
            return 18
        }
        if isSelected {
            return 15
        }
        if item.isBookmarked || item.hasError {
            return 12
        }
        return 8
    }

    private func previewCard(
        for item: TurnJumpRailItem,
        totalCount: Int,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Text("#\(item.turnIndex + 1)/\(totalCount)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                Text(item.speakerLabel)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                if item.isBookmarked {
                    Image(systemName: "star.fill")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.needs)
                }
                if item.hasError {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.failed)
                }
            }
            Text(item.preview)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .lineLimit(2)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: 220, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.s1)
        )
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
        )
        .allowsHitTesting(false)
    }

    private func panelContent(
        items: [TurnJumpRailItem],
        currentId: String?,
        palette: AgentFlowPalette
    ) -> some View {
        let filtered = TurnJumpRailNavigation.filteredItems(items, bookmarkedOnly: bookmarkedOnly)
        let bookmarkCount = items.reduce(0) { $0 + ($1.isBookmarked ? 1 : 0) }
        let canPrev = TurnJumpRailNavigation.canStep(in: items, currentId: currentId, delta: -1, bookmarkedOnly: bookmarkedOnly)
        let canNext = TurnJumpRailNavigation.canStep(in: items, currentId: currentId, delta: 1, bookmarkedOnly: bookmarkedOnly)

        return VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("대화 차례 이동")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                Text("\(filtered.count)/\(items.count)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                Button {
                    isPanelPresented = false
                } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                        .background(Circle().fill(palette.s2))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("닫기")
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u3)

            HStack(spacing: AgentFlowSpace.u2) {
                filterPill(
                    title: "전체 \(items.count)",
                    isSelected: !bookmarkedOnly,
                    palette: palette
                ) {
                    bookmarkedOnly = false
                }
                filterPill(
                    title: "책갈피 \(bookmarkCount)",
                    isSelected: bookmarkedOnly,
                    palette: palette
                ) {
                    bookmarkedOnly = true
                }
                .accessibilityIdentifier("turn-jump-filter-bookmarked")
                Spacer(minLength: 0)
                stepButton(
                    systemName: "chevron.up",
                    label: "이전 차례",
                    identifier: "turn-jump-prev",
                    enabled: canPrev,
                    palette: palette
                ) {
                    if let target = TurnJumpRailNavigation.stepTarget(
                        in: items,
                        currentId: currentId,
                        delta: -1,
                        bookmarkedOnly: bookmarkedOnly
                    ) {
                        jump(to: target)
                    }
                }
                stepButton(
                    systemName: "chevron.down",
                    label: "다음 차례",
                    identifier: "turn-jump-next",
                    enabled: canNext,
                    palette: palette
                ) {
                    if let target = TurnJumpRailNavigation.stepTarget(
                        in: items,
                        currentId: currentId,
                        delta: 1,
                        bookmarkedOnly: bookmarkedOnly
                    ) {
                        jump(to: target)
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowSpace.u2_5)

            Divider().overlay(palette.line)

            if filtered.isEmpty {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "star")
                        .font(.system(size: AgentFlowComponentSize.iconLg))
                        .foregroundStyle(palette.fg4)
                    Text("저장한 책갈피가 없어요")
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                    Text("각 차례의 별 버튼으로 중요한 지점을 저장할 수 있어요.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .multilineTextAlignment(.center)
                }
                .padding(AgentFlowSpace.u6)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ScrollView {
                    LazyVStack(spacing: AgentFlowSpace.u1_5) {
                        ForEach(filtered) { item in
                            turnRow(item: item, isSelected: item.id == currentId, palette: palette)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                }
            }
        }
        .background(palette.bg)
    }

    private func filterPill(
        title: String,
        isSelected: Bool,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(isSelected ? palette.actionInk : palette.fg2)
                .padding(.horizontal, AgentFlowSpace.u2_5)
                .padding(.vertical, AgentFlowSpace.u1)
                .background(
                    Capsule(style: .continuous)
                        .fill(isSelected ? palette.action : palette.s2)
                )
                .overlay(
                    Capsule(style: .continuous)
                        .strokeBorder(isSelected ? palette.action : palette.line, lineWidth: AgentFlowBorder.hairline)
                )
        }
        .buttonStyle(.plain)
    }

    private func stepButton(
        systemName: String,
        label: String,
        identifier: String,
        enabled: Bool,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                .foregroundStyle(enabled ? palette.fg : palette.fg4)
                .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .fill(enabled ? palette.s2 : palette.s1)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : AgentFlowOpacity.disabled)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }

    private func turnRow(
        item: TurnJumpRailItem,
        isSelected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        return HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Button {
                jump(to: item)
                isPanelPresented = false
            } label: {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text("#\(item.turnIndex + 1)")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(isSelected ? palette.action : palette.fg3)
                        Text(item.speakerLabel)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                        if item.hasError {
                            Text("오류")
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.failed)
                        }
                        Spacer(minLength: 0)
                        if let timestamp = item.timestamp {
                            Text(RelativeAge.label(from: timestamp, now: Date()))
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg4)
                        }
                    }
                    Text(item.preview)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg2)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("turn-jump-row-\(item.id)")

            Button {
                bookmarkStore.toggle(scope: scope, turnId: item.id)
            } label: {
                Image(systemName: item.isBookmarked ? "star.fill" : "star")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    .foregroundStyle(item.isBookmarked ? palette.needs : palette.fg4)
                    .frame(width: AgentFlowComponentSize.controlSm, height: AgentFlowComponentSize.controlSm)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(item.isBookmarked ? "책갈피 해제" : "책갈피 저장")
            .accessibilityIdentifier("turn-jump-bookmark-\(item.id)")
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .background(shape.fill(isSelected ? palette.sel : palette.s1))
        .overlay(
            shape.strokeBorder(
                isSelected ? palette.action.opacity(AgentFlowOpacity.muted) : palette.line,
                lineWidth: AgentFlowBorder.hairline
            )
        )
    }

    private func jump(to item: TurnJumpRailItem) {
        activeId = item.id
        onJump(item)
    }

    private func resetTransientState() {
        activeId = nil
        draggingItemId = nil
        isPanelPresented = false
        bookmarkedOnly = false
    }
}
