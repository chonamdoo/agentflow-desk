import AgentFlowDomain
import Foundation

public struct HostPressureSnoozeStore {
    private static let keyPrefix = "host.pressure.snooze."

    private let defaults: UserDefaults

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
    }

    public func load(hostId: String) -> HostPressureSnooze? {
        defaults.data(forKey: Self.keyPrefix + hostId)
            .flatMap { try? JSONDecoder().decode(HostPressureSnooze.self, from: $0) }
    }

    public func save(_ snooze: HostPressureSnooze?, hostId: String) {
        let key = Self.keyPrefix + hostId
        guard let snooze, let data = try? JSONEncoder().encode(snooze) else {
            defaults.removeObject(forKey: key)
            return
        }
        defaults.set(data, forKey: key)
    }
}
