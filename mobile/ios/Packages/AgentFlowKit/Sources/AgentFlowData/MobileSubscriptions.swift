import AgentFlowDomain
import Foundation

package struct MobileSubscription: Identifiable, Hashable, Sendable {
    package struct Account: Identifiable, Hashable, Sendable {
        package let id: String
        package let label: String
        package let periods: [Period]

        package var primary: Period? {
            let known = periods.filter { $0.remaining != nil }
            return known.first { $0.label == "5시간" } ?? known.first
        }
    }

    package struct Period: Identifiable, Hashable, Sendable {
        package let id: String
        package let label: String
        package let remaining: Int?
        package let reset: Date?
    }

    package let id: String
    package let title: String
    package let accounts: [Account]

    private static func provider(_ raw: String?) -> String {
        let value = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() ?? ""
        return AccountFailoverProvider(wire: value)?.rawValue ?? value
    }

    private static func period(_ window: UsageLimitsDTO.Window, now: Date) -> Period? {
        guard window.stale != true, !["expired", "stale"].contains(window.status.lowercased()),
              window.resetsAt?.date.map({ $0 > now }) ?? true else { return nil }
        let label = switch window.windowId.lowercased() {
        case "5h", "5hour", "five_hour", "5시간": "5시간"
        case "weekly", "week", "7d", "seven_day", "주간": "주간"
        default: window.label.isEmpty ? window.windowId : window.label
        }
        let remaining = window.usedPercent.flatMap { used -> Int? in
            guard used.isFinite, used >= 0 else { return nil }
            return used >= 100 ? 0 : max(1, Int((100 - used).rounded()))
        }
        return Period(id: window.windowId, label: label, remaining: remaining, reset: window.resetsAt?.date)
    }

    package static func groups(
        accounts: ProviderAccountsResponseDTO, limits: UsageLimitsDTO?,
        selected: String?, now: Date = Date()
    ) -> [Self] {
        var order: [String] = []
        var grouped: [String: [Account]] = [:]
        let sorted = (accounts.accounts ?? []).sorted {
            ($0.account?.priority ?? 0) < ($1.account?.priority ?? 0)
        }
        for envelope in sorted {
            guard let info = envelope.account,
                  info.archivedAt == nil, info.enabled == true, info.authMode == "subscription_cli",
                  let accountID = info.id ?? envelope.id, !accountID.isEmpty else { continue }
            let key = provider(info.providerKind)
            guard !key.isEmpty, grouped[key]?.contains(where: { $0.id == accountID }) != true else { continue }
            var seen = Set<String>()
            let periods = (limits?.windows ?? []).compactMap { window -> Period? in
                guard provider(window.provider) == key, window.accountId == accountID,
                      let result = period(window, now: now), seen.insert(result.id).inserted else { return nil }
                return result
            }
            let name = info.label?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let account = Account(id: accountID, label: name.isEmpty ? "구독 계정" : name, periods: periods)
            if grouped[key] == nil { order.append(key) }
            if selected == accountID {
                grouped[key, default: []].insert(account, at: 0)
            } else {
                grouped[key, default: []].append(account)
            }
        }
        return order.map { key in
            Self(id: key, title: key == "agy" ? "AGY" : key.capitalized, accounts: grouped[key] ?? [])
        }
    }
}
