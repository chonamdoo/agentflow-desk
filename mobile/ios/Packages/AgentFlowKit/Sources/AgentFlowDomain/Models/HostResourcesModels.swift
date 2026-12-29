import Darwin
import Foundation

public enum HostPressureKind: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case cpu
    case memory
    case disk

    public static func fromWire(_ raw: String?) -> HostPressureKind? {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              !normalized.isEmpty else {
            return nil
        }
        return HostPressureKind(rawValue: normalized)
    }
}

public enum HostServerSource: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case project
    case agent
    case host

    public var labelKo: String {
        switch self {
        case .project: return "프로젝트"
        case .agent: return "에이전트"
        case .host: return "호스트"
        }
    }

    public var rank: Int {
        switch self {
        case .project: return 1
        case .agent: return 2
        case .host: return 3
        }
    }

    public static func fromWire(_ raw: String?) -> HostServerSource {
        guard let normalized = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              let source = HostServerSource(rawValue: normalized) else {
            return .host
        }
        return source
    }
}

public struct HostResourcesSnapshot: Codable, Sendable, Equatable, Hashable {
    public let hostName: String?
    public let cpuCores: Int
    public let loadAvg1m: Double?
    public let cpuBusyRatio: Double?
    public let overloaded: Bool
    public let pressureKind: String?
    public let memoryTotalBytes: Int64?
    public let memoryUsedBytes: Int64?
    public let diskTotalBytes: Int64?
    public let diskFreeBytes: Int64?
    public let diskLow: Bool
    public let waitingTasksCount: Int
    public let sampledAt: String

    public init(
        hostName: String? = nil,
        cpuCores: Int = 0,
        loadAvg1m: Double? = nil,
        cpuBusyRatio: Double? = nil,
        overloaded: Bool = false,
        pressureKind: String? = nil,
        memoryTotalBytes: Int64? = nil,
        memoryUsedBytes: Int64? = nil,
        diskTotalBytes: Int64? = nil,
        diskFreeBytes: Int64? = nil,
        diskLow: Bool = false,
        waitingTasksCount: Int = 0,
        sampledAt: String = ""
    ) {
        self.hostName = hostName
        self.cpuCores = cpuCores
        self.loadAvg1m = loadAvg1m
        self.cpuBusyRatio = cpuBusyRatio
        self.overloaded = overloaded
        self.pressureKind = pressureKind
        self.memoryTotalBytes = memoryTotalBytes
        self.memoryUsedBytes = memoryUsedBytes
        self.diskTotalBytes = diskTotalBytes
        self.diskFreeBytes = diskFreeBytes
        self.diskLow = diskLow
        self.waitingTasksCount = waitingTasksCount
        self.sampledAt = sampledAt
    }
}

public struct HostLocalServer: Codable, Sendable, Equatable, Hashable, Identifiable {
    public let port: Int
    public let host: String
    public let url: String
    public let label: String
    public let source: String
    public let projectId: String?

    public var id: String {
        "\(source)-\(projectId ?? "")-\(host):\(port)"
    }

    public init(
        port: Int,
        host: String,
        url: String,
        label: String = "",
        source: String,
        projectId: String? = nil
    ) {
        self.port = port
        self.host = host
        self.url = url
        self.label = label
        self.source = source
        self.projectId = projectId
    }
}

public struct HostResourcesChangedPayload: Sendable, Equatable, Hashable {
    public let hostResources: HostResourcesSnapshot
    public let servers: [HostLocalServer]?

    public init(
        hostResources: HostResourcesSnapshot,
        servers: [HostLocalServer]?
    ) {
        self.hostResources = hostResources
        self.servers = servers
    }
}

public enum HostResourcesRealtimeEvent: Sendable, Equatable {
    case changed(HostResourcesChangedPayload)
    case reconnected
    case disconnected
}

public struct FormattedHostPressureAlert: Sendable, Equatable {
    public let kind: HostPressureKind
    public let title: String
    public let reason: String?
    public let metrics: String

    public init(
        kind: HostPressureKind,
        title: String,
        reason: String? = nil,
        metrics: String = ""
    ) {
        self.kind = kind
        self.title = title
        self.reason = reason
        self.metrics = metrics
    }
}

public enum HostResourcesDeckPriority: Int, Sendable, Equatable, Comparable {
    case critical = 0
    case normal = 1

    public static func < (lhs: HostResourcesDeckPriority, rhs: HostResourcesDeckPriority) -> Bool {
        lhs.rawValue < rhs.rawValue
    }
}

public struct HostResourcesDeckEntry: Sendable, Equatable, Identifiable {
    public let id: String
    public let priority: HostResourcesDeckPriority
    public let kind: HostPressureKind
    public let title: String
    public let metrics: String
    public let isStale: Bool

    public init(
        id: String,
        priority: HostResourcesDeckPriority,
        kind: HostPressureKind,
        title: String,
        metrics: String,
        isStale: Bool
    ) {
        self.id = id
        self.priority = priority
        self.kind = kind
        self.title = title
        self.metrics = metrics
        self.isStale = isStale
    }
}

public struct HostResourcesState: Sendable, Equatable {
    public static let stalenessInterval: TimeInterval = 30

    public var hostId: String?
    public var hostResources: HostResourcesSnapshot?
    public var servers: [HostLocalServer]
    public var serversLoaded: Bool
    public var isOffline: Bool
    public var isSheetOpen: Bool
    public var lastUpdatedAt: Date?
    public var errorMessage: String?
    public var pressureSnooze: HostPressureSnooze?

    public init(
        hostId: String? = nil,
        hostResources: HostResourcesSnapshot? = nil,
        servers: [HostLocalServer] = [],
        serversLoaded: Bool = false,
        isOffline: Bool = false,
        isSheetOpen: Bool = false,
        lastUpdatedAt: Date? = nil,
        errorMessage: String? = nil,
        pressureSnooze: HostPressureSnooze? = nil
    ) {
        self.hostId = hostId
        self.hostResources = hostResources
        self.servers = servers
        self.serversLoaded = serversLoaded
        self.isOffline = isOffline
        self.isSheetOpen = isSheetOpen
        self.lastUpdatedAt = lastUpdatedAt
        self.errorMessage = errorMessage
        self.pressureSnooze = pressureSnooze
    }

    public var activePressureKind: HostPressureKind? {
        guard !isOffline else { return nil }
        return HostResourcesFormatter.resolvePressureKind(hostResources)
    }

    public func isPressureSnoozed(now: Date = Date()) -> Bool {
        guard let activePressureKind, let pressureSnooze else { return false }
        return pressureSnooze.hides(activePressureKind, now: now)
    }

    public func visiblePressureKind(now: Date = Date()) -> HostPressureKind? {
        guard isPressureSnoozed(now: now) else { return activePressureKind }
        return hostResources?.diskLow == true ? .disk : nil
    }

    mutating func updateSnooze(now: Date) -> [HostResourcesEffect] {
        guard let hostId, !isOffline, let current = pressureSnooze else { return [] }
        let updated = current.observing(activePressureKind, now: now)
        guard updated != current else { return [] }
        pressureSnooze = updated
        return [.saveSnooze(hostId: hostId, snooze: updated)]
    }

    public func isStale(now: Date) -> Bool {
        guard let referenceDate = lastUpdatedAt ?? HostResourcesFormatter.parseSampledAt(hostResources?.sampledAt) else {
            return false
        }
        return now.timeIntervalSince(referenceDate) > Self.stalenessInterval
    }

    public func visibleProjectServers(currentProjectId: String?) -> [HostLocalServer] {
        HostResourcesFormatter.sortAndFilterServers(
            servers,
            currentProjectId: currentProjectId,
            mobileOnly: true
        )
    }

    public func showServerEntry(currentProjectId: String?, now: Date = Date()) -> Bool {
        !isOffline
            && visiblePressureKind(now: now) == nil
            && serversLoaded
            && !visibleProjectServers(currentProjectId: currentProjectId).isEmpty
    }

    public func deckEntries(now: Date = Date()) -> [HostResourcesDeckEntry] {
        guard let kind = visiblePressureKind(now: now),
              let alert = HostResourcesFormatter.formatPressureAlert(hostResources, kind: kind, compact: true) else {
            return []
        }
        return [
            HostResourcesDeckEntry(
                id: "host-resource-pressure-\(alert.kind.rawValue)",
                priority: .critical,
                kind: alert.kind,
                title: alert.title,
                metrics: alert.metrics,
                isStale: isStale(now: now)
            )
        ]
    }
}

public enum HostResourcesIntent: Sendable, Equatable {
    case syncActiveHost(hostId: String?)
    case resetForConnectionChange
    case setOffline(Bool)
    case load
    case reconnected
    case statusLoaded(
        hostId: String?,
        resources: HostResourcesSnapshot?,
        servers: [HostLocalServer]?,
        receivedAt: Date = Date()
    )
    case realtimeChanged(
        hostId: String?,
        payload: HostResourcesChangedPayload,
        receivedAt: Date = Date()
    )
    case checkStaleness(now: Date = Date())
    case unauthorized
    case loadFailed(String)
    case openSheet
    case closeSheet
    case snoozeRestored(hostId: String, snooze: HostPressureSnooze?)
    case snoozePressure(HostPressureSnoozeChoice, now: Date = Date())
    case showPressureAgain
}

public enum HostResourcesEffect: Sendable, Equatable {
    case fetchStatus
    case restoreSnooze(hostId: String)
    case saveSnooze(hostId: String, snooze: HostPressureSnooze?)
}

public struct HostResourcesReducer: MviReducer {
    public init() {}

    public func reduce(
        state: HostResourcesState,
        intent: HostResourcesIntent
    ) -> ReduceResult<HostResourcesState, HostResourcesEffect> {
        var next = state
        switch intent {
        case .syncActiveHost(let hostId):
            guard let hostId, !hostId.isEmpty else {
                return ReduceResult(state: HostResourcesState(isOffline: state.isOffline))
            }
            if state.hostId == hostId {
                return ReduceResult(state: state)
            }
            return ReduceResult(
                state: HostResourcesState(hostId: hostId, isOffline: state.isOffline),
                effects: [.restoreSnooze(hostId: hostId)] + (state.isOffline ? [] : [.fetchStatus])
            )

        case .resetForConnectionChange:
            return ReduceResult(state: HostResourcesState(isOffline: state.isOffline))

        case .setOffline(let offline):
            guard state.isOffline != offline else { return ReduceResult(state: state) }
            next.isOffline = offline
            if offline {
                next.isSheetOpen = false
                return ReduceResult(state: next)
            }
            return ReduceResult(state: next, effects: [.fetchStatus])

        case .load:
            guard !state.isOffline else { return ReduceResult(state: state) }
            return ReduceResult(state: state, effects: [.fetchStatus])

        case .reconnected:
            next.isOffline = false
            return ReduceResult(state: next, effects: [.fetchStatus])

        case .statusLoaded(let hostId, let resources, let servers, let receivedAt):
            if let currentHost = state.hostId, let hostId, currentHost != hostId {
                return ReduceResult(state: state)
            }
            let sameHost = state.hostId == nil || state.hostId == hostId
            let existingSampledAt = sameHost ? state.hostResources?.sampledAt : nil
            if !HostResourcesFormatter.shouldAcceptSnapshot(
                existingSampledAt: existingSampledAt,
                incomingSampledAt: resources?.sampledAt
            ) {
                return ReduceResult(state: state)
            }
            next.hostId = hostId ?? state.hostId
            if let resources {
                next.hostResources = resources
            }
            if let servers {
                next.servers = servers
                next.serversLoaded = true
            }
            next.lastUpdatedAt = receivedAt
            next.errorMessage = nil
            let effects = resources == nil ? [] : next.updateSnooze(now: receivedAt)
            return ReduceResult(state: next, effects: effects)

        case .realtimeChanged(let hostId, let payload, let receivedAt):
            if let currentHost = state.hostId, let hostId, currentHost != hostId {
                return ReduceResult(state: state)
            }
            let sameHost = state.hostId == nil || state.hostId == hostId
            let existingSampledAt = sameHost ? state.hostResources?.sampledAt : nil
            if !HostResourcesFormatter.shouldAcceptSnapshot(
                existingSampledAt: existingSampledAt,
                incomingSampledAt: payload.hostResources.sampledAt
            ) {
                return ReduceResult(state: state)
            }
            next.hostId = hostId ?? state.hostId
            next.hostResources = payload.hostResources
            if let servers = payload.servers {
                next.servers = servers
                next.serversLoaded = true
            }
            next.lastUpdatedAt = receivedAt
            next.errorMessage = nil
            let effects = next.updateSnooze(now: receivedAt)
            return ReduceResult(state: next, effects: effects)

        case .checkStaleness(let now):
            let effects = next.updateSnooze(now: now)
            guard !state.isOffline, state.isStale(now: now) else {
                return ReduceResult(state: next, effects: effects)
            }
            return ReduceResult(state: next, effects: effects + [.fetchStatus])

        case .unauthorized:
            return ReduceResult(state: HostResourcesState(hostId: nil, isOffline: state.isOffline))

        case .loadFailed(let message):
            next.errorMessage = message
            return ReduceResult(state: next)

        case .openSheet:
            guard !state.isOffline else { return ReduceResult(state: state) }
            next.isSheetOpen = true
            return ReduceResult(state: next)

        case .closeSheet:
            next.isSheetOpen = false
            return ReduceResult(state: next)

        case .snoozeRestored(let hostId, let snooze):
            guard state.hostId == hostId else { return ReduceResult(state: state) }
            next.pressureSnooze = snooze
            return ReduceResult(state: next)

        case .snoozePressure(let choice, let now):
            guard let hostId = state.hostId,
                  let kind = state.activePressureKind,
                  let snooze = HostPressureSnooze(kind: kind, choice: choice, now: now) else {
                return ReduceResult(state: state)
            }
            next.pressureSnooze = snooze
            next.isSheetOpen = false
            return ReduceResult(state: next, effects: [.saveSnooze(hostId: hostId, snooze: snooze)])

        case .showPressureAgain:
            guard let hostId = state.hostId, state.pressureSnooze != nil else { return ReduceResult(state: state) }
            next.pressureSnooze = nil
            return ReduceResult(state: next, effects: [.saveSnooze(hostId: hostId, snooze: nil)])
        }
    }
}

public enum HostResourcesFormatter {
    public static let initialServerCount = 3

    private static let gib: Double = 1024.0 * 1024.0 * 1024.0
    private static let gb: Double = 1_000_000_000.0

    public static func resolvePressureKind(_ resources: HostResourcesSnapshot?) -> HostPressureKind? {
        guard let resources else { return nil }
        if let explicit = HostPressureKind.fromWire(resources.pressureKind) {
            return explicit
        }
        if resources.diskLow { return .disk }
        if resources.overloaded { return .cpu }
        return nil
    }

    public static func formatPressureAlert(
        _ resources: HostResourcesSnapshot?,
        kind requestedKind: HostPressureKind? = nil,
        compact: Bool = false
    ) -> FormattedHostPressureAlert? {
        guard let resources, let kind = requestedKind ?? resolvePressureKind(resources) else {
            return nil
        }
        switch kind {
        case .cpu:
            let trimmedHost = resources.hostName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let name = trimmedHost.isEmpty ? "컴퓨터" : trimmedHost
            let title = "\(name)\(koreanSubjectParticle(name)) 바빠요"
            let reason: String?
            if compact {
                reason = nil
            } else if resources.waitingTasksCount > 0 {
                reason = "작업 \(resources.waitingTasksCount)개가 빈 CPU를 기다리고 있어요"
            } else {
                reason = "작업이 평소보다 느릴 수 있어요"
            }
            var parts: [String] = []
            if let ratio = resources.cpuBusyRatio {
                parts.append("CPU \(Int((ratio * 100.0).rounded()))%")
            }
            if resources.waitingTasksCount > 0 {
                parts.append("대기 \(resources.waitingTasksCount)")
            }
            if resources.diskLow, let free = formatDiskFree(resources) {
                parts.append(free)
            }
            return FormattedHostPressureAlert(
                kind: kind,
                title: title,
                reason: reason,
                metrics: parts.joined(separator: " · ")
            )

        case .memory:
            var parts: [String] = []
            if let used = resources.memoryUsedBytes,
               let total = resources.memoryTotalBytes,
               total > 0 {
                parts.append("\(formatOneDecimal(Double(used), unit: gib)) / \(formatOneDecimal(Double(total), unit: gib)) GB 사용 중")
            }
            if resources.diskLow, let free = formatDiskFree(resources) {
                parts.append(free)
            }
            return FormattedHostPressureAlert(
                kind: kind,
                title: "메모리가 거의 다 찼어요",
                reason: nil,
                metrics: parts.joined(separator: " · ")
            )

        case .disk:
            var parts: [String] = []
            if let free = formatDiskFree(resources) {
                parts.append(free)
            }
            if !compact {
                parts.append("빌드가 멈출 수 있어요")
            }
            return FormattedHostPressureAlert(
                kind: kind,
                title: "저장 공간이 부족해요",
                reason: nil,
                metrics: parts.joined(separator: " · ")
            )
        }
    }

    public static func sortAndFilterServers(
        _ servers: [HostLocalServer],
        currentProjectId: String? = nil,
        mobileOnly: Bool = true
    ) -> [HostLocalServer] {
        let normalizedProjectId = currentProjectId?.trimmingCharacters(in: .whitespacesAndNewlines)
        func rank(_ server: HostLocalServer) -> Int {
            let source = HostServerSource.fromWire(server.source)
            if source == .project,
               let normalizedProjectId,
               !normalizedProjectId.isEmpty,
               server.projectId == normalizedProjectId {
                return 0
            }
            return source.rank
        }
        return servers
            .filter { !mobileOnly || HostServerSource.fromWire($0.source) == .project }
            .sorted { lhs, rhs in
                let leftRank = rank(lhs)
                let rightRank = rank(rhs)
                if leftRank != rightRank {
                    return leftRank < rightRank
                }
                return lhs.port < rhs.port
            }
    }

    public static func formatServerAddress(_ server: HostLocalServer) -> String {
        "\(server.host):\(server.port)"
    }

    private static func isLoopbackIPv4(_ addr: in_addr) -> Bool {
        let raw = UInt32(bigEndian: addr.s_addr)
        let firstOctet = UInt8((raw >> 24) & 0xff)
        return firstOctet == 127 || raw == 0
    }

    private static func isLoopbackIPv6(_ addr: in6_addr) -> Bool {
        let bytes = withUnsafeBytes(of: addr) { Array($0) }
        guard bytes.count == 16 else { return false }
        let isLoopback = bytes[0..<15].allSatisfy { $0 == 0 } && bytes[15] == 1
        if isLoopback {
            return true
        }
        let isUnspecified = bytes.allSatisfy { $0 == 0 }
        if isUnspecified {
            return true
        }
        let isIPv4Mapped = bytes[0..<10].allSatisfy { $0 == 0 } && bytes[10] == 0xff && bytes[11] == 0xff
        if isIPv4Mapped {
            return bytes[12] == 127 || (bytes[12] == 0 && bytes[13] == 0 && bytes[14] == 0 && bytes[15] == 0)
        }
        return false
    }

    public static func isLoopbackHost(_ raw: String) -> Bool {
        var normalized = raw.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        while normalized.hasSuffix(".") {
            normalized.removeLast()
        }
        if normalized.hasPrefix("[") && normalized.hasSuffix("]") && normalized.count >= 2 {
            normalized = String(normalized.dropFirst().dropLast())
            while normalized.hasSuffix(".") {
                normalized.removeLast()
            }
        }
        guard !normalized.isEmpty else { return false }
        if normalized == "localhost" || normalized.hasSuffix(".localhost") {
            return true
        }
        var v4 = in_addr()
        if normalized.withCString({ inet_pton(AF_INET, $0, &v4) }) == 1, isLoopbackIPv4(v4) {
            return true
        }
        if normalized.withCString({ inet_aton($0, &v4) }) != 0 {
            return isLoopbackIPv4(v4)
        }
        var v6 = in6_addr()
        if normalized.withCString({ inet_pton(AF_INET6, $0, &v6) }) == 1 {
            return isLoopbackIPv6(v6)
        }
        return false
    }

    public static func isLoopbackURL(_ url: URL) -> Bool {
        guard let host = url.host else { return false }
        return isLoopbackHost(host)
    }

    public static func serverOpenURL(_ server: HostLocalServer) -> URL? {
        if let direct = OverviewSummary.safeOpenURL(server.url, allowLoopback: true) {
            return direct
        }
        let host = server.host.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !host.isEmpty, server.port > 0, server.port <= 65535 else {
            return nil
        }
        let formattedHost = host.contains(":") && !host.hasPrefix("[") ? "[\(host)]" : host
        return OverviewSummary.safeOpenURL("http://\(formattedHost):\(server.port)", allowLoopback: true)
    }

    public static func remoteOpenURL(_ server: HostLocalServer) -> URL? {
        guard let url = serverOpenURL(server), !isLoopbackURL(url) else {
            return nil
        }
        return url
    }

    public static func formatServerSubtitle(_ server: HostLocalServer) -> String {
        let sourceLabel = HostServerSource.fromWire(server.source).labelKo
        let address = formatServerAddress(server)
        let trimmedLabel = server.label.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedLabel.isEmpty, trimmedLabel != address else {
            return sourceLabel
        }
        return "\(sourceLabel) · \(trimmedLabel)"
    }

    public static func isCurrentProjectServer(_ server: HostLocalServer, currentProjectId: String?) -> Bool {
        guard HostServerSource.fromWire(server.source) == .project,
              let projectId = currentProjectId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !projectId.isEmpty else {
            return false
        }
        return server.projectId == projectId
    }

    public static func koreanSubjectParticle(_ text: String) -> String {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let lastScalar = trimmed.unicodeScalars.last else { return "가" }
        let code = Int(lastScalar.value) - 0xAC00
        guard code >= 0, code < 11_172 else { return "가" }
        return code % 28 != 0 ? "이" : "가"
    }

    public static func parseSampledAt(_ raw: String?) -> Date? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return nil
        }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let date = fractional.date(from: trimmed) {
            return date
        }
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]
        return standard.date(from: trimmed)
    }

    public static func shouldAcceptSnapshot(
        existingSampledAt: String?,
        incomingSampledAt: String?
    ) -> Bool {
        guard let existing = parseSampledAt(existingSampledAt),
              let incoming = parseSampledAt(incomingSampledAt) else {
            return true
        }
        return incoming >= existing
    }

    private static func formatDiskFree(_ resources: HostResourcesSnapshot) -> String? {
        guard let freeBytes = resources.diskFreeBytes else { return nil }
        return "남은 공간 \(formatOneDecimal(Double(freeBytes), unit: gb)) GB"
    }

    private static func formatOneDecimal(_ value: Double, unit: Double) -> String {
        let rounded = ((value / unit) * 10.0).rounded() / 10.0
        let formatter = NumberFormatter()
        formatter.locale = Locale(identifier: "ko_KR")
        formatter.numberStyle = .decimal
        formatter.minimumFractionDigits = 0
        formatter.maximumFractionDigits = 1
        return formatter.string(from: NSNumber(value: rounded)) ?? String(format: "%.1f", rounded)
    }
}
