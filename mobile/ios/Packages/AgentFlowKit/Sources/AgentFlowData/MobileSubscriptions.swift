import Foundation

package struct MobileSubscriptionPage: Decodable, Sendable {
    private struct Summary: Decodable, Sendable {
        let refreshAfterSeconds: Int
        let entries: [MobileSubscription]
    }

    private let summary: Summary?

    package func readings(selected: String?, now: Date) throws -> Readings? {
        guard let summary else { return nil }
        guard summary.refreshAfterSeconds > 0 else { throw URLError(.cannotParseResponse) }
        var refreshAfter = TimeInterval(summary.refreshAfterSeconds)
        var rows: [MobileSubscription] = []
        var seen = Set<MobileSubscription.ID>()
        for entry in summary.entries {
            guard !entry.provider.isEmpty, !entry.accountId.isEmpty, seen.insert(entry.id).inserted else { continue }
            if case .remaining = entry.amount(at: now), let reset = entry.reset {
                refreshAfter = min(refreshAfter, reset.timeIntervalSince(now))
            }
            if entry.accountId == selected {
                rows.insert(entry, at: 0)
            } else {
                rows.append(entry)
            }
        }
        return Readings(rows: rows, refreshAfter: refreshAfter)
    }

    package struct Readings: Sendable {
        package let rows: [MobileSubscription]
        package let refreshAfter: TimeInterval
    }
}

package struct MobileSubscription: Decodable, Identifiable, Sendable {
    package struct ID: Hashable, Sendable {
        let provider: String
        let account: String
    }

    package enum Amount: Equatable, Sendable {
        case remaining(Int), unknown, expired, stale, unmetered
    }

    package let provider: String
    package let accountId: String
    private let displayName: String
    private let accountLabel: String?
    private let source: String
    private let state: String
    private let remainingPercent: Int?
    private let observedAt: FlexibleTimestamp?
    private let resetsAt: FlexibleTimestamp?
    package let windowId: String?

    package var id: ID { ID(provider: provider, account: accountId) }
    package var title: String { displayName.isEmpty ? provider : displayName }
    package var label: String {
        let label = accountLabel?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !label.isEmpty { return title + " · " + label }
        return source == "host" ? title + " · 기본" : title
    }
    package var observed: Date? { observedAt?.date }
    package var reset: Date? { resetsAt?.date }

    package func amount(at now: Date) -> Amount {
        switch state {
        case "expired": return .expired
        case "stale": return .stale
        case "unmetered": return .unmetered
        case "available":
            if let resetsAt {
                guard let reset = resetsAt.date else { return .unknown }
                if reset <= now { return .expired }
            }
            guard let remainingPercent, (0...100).contains(remainingPercent) else { return .unknown }
            return .remaining(remainingPercent)
        default: return .unknown
        }
    }
}
