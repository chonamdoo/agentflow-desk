import Foundation

public struct ProviderId: Hashable, Sendable, Identifiable {
    public let wire: String
    public var id: String { wire }

    public init(_ wire: String) {
        self.wire = wire
    }

    public static func == (lhs: ProviderId, rhs: ProviderId) -> Bool {
        lhs.wire.lowercased() == rhs.wire.lowercased()
    }

    public func hash(into hasher: inout Hasher) {
        hasher.combine(wire.lowercased())
    }
}
