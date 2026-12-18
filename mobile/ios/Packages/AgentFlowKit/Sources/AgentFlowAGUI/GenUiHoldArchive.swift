import Foundation

struct GenUiHoldRecord: Codable, Sendable, Equatable {
    let hostId: String
    let botId: String
    let isThreadHeld: Bool
    let heldBlocks: [String]
    let submittedBlocks: [String]
}

public struct GenUiHoldArchive: Sendable {
    static let key = "agentflow.genui.holds.v1"
    private let suiteName: String?

    public init(suiteName: String? = nil) {
        self.suiteName = suiteName
    }

    private var defaults: UserDefaults {
        suiteName.flatMap { UserDefaults(suiteName: $0) } ?? .standard
    }

    func load() -> [GenUiHoldRecord] {
        guard let data = defaults.data(forKey: Self.key) else { return [] }
        return (try? JSONDecoder().decode([GenUiHoldRecord].self, from: data)) ?? []
    }

    func save(_ records: [GenUiHoldRecord]) {
        guard !records.isEmpty else { return defaults.removeObject(forKey: Self.key) }
        guard let data = try? JSONEncoder().encode(records) else { return }
        defaults.set(data, forKey: Self.key)
    }
}
