import Foundation

package final class SentSessionBox: @unchecked Sendable {
    private let lock = NSLock()
    private var reported: String?

    package init() {}

    package func record(_ sessionId: String?) {
        lock.withLock { reported = sessionId }
    }

    package func destination(sentTo sessionId: String) -> String? {
        let value = lock.withLock { reported }?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let value, !value.isEmpty, value != sessionId else { return nil }
        return value
    }
}

package enum SentSessionCapture {
    @TaskLocal package static var current: SentSessionBox?

    package static func send(
        to sessionId: String,
        _ operation: @Sendable () async throws -> String
    ) async throws -> (status: String, movedTo: String?) {
        let box = SentSessionBox()
        let status = try await $current.withValue(box) { try await operation() }
        return (status, box.destination(sentTo: sessionId))
    }
}
