import Foundation

struct GenUiHoldRecord: Codable, Sendable, Equatable {
    let hostId: String
    let botId: String
    let isThreadHeld: Bool
    let heldBlocks: [String]
    let submittedBlocks: [String]
}

public struct GenUiHoldArchive: Sendable {
    enum LoadState: Sendable, Equatable {
        case empty
        case loaded([GenUiHoldRecord])
        case corrupt
    }

    static let key = "agentflow.genui.holds.v1"
    private let suiteName: String?

    public init(suiteName: String? = nil) {
        self.suiteName = suiteName
    }

    private var defaults: UserDefaults {
        suiteName.flatMap { UserDefaults(suiteName: $0) } ?? .standard
    }

    func loadState() -> LoadState {
        guard defaults.object(forKey: Self.key) != nil else { return .empty }
        guard let data = defaults.data(forKey: Self.key),
              let records = try? JSONDecoder().decode([GenUiHoldRecord].self, from: data) else {
            return .corrupt
        }
        return .loaded(records)
    }

    func load() -> [GenUiHoldRecord] {
        if case .loaded(let records) = loadState() { return records }
        return []
    }

    func save(_ records: [GenUiHoldRecord]) {
        guard !records.isEmpty else { return defaults.removeObject(forKey: Self.key) }
        guard let data = try? JSONEncoder().encode(records) else { return }
        defaults.set(data, forKey: Self.key)
    }
}
