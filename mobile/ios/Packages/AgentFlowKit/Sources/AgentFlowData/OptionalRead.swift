import AgentFlowDomain
import Foundation

package enum OptionalRead {
    static let authFailureCodes: Set<String> = ["unauthorized", "sign_in_required", "session_expired", "token_revoked"]

    package static func isAuthFailure(code: String) -> Bool {
        authFailureCodes.contains(code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
    }

    static func value<Value>(_ read: () async throws -> Value) async throws -> Value? {
        do {
            return try await read()
        } catch {
            try Task.checkCancellation()
            if isFatal(error) { throw error }
            return nil
        }
    }

    static func isFatal(_ error: Error) -> Bool {
        if error is CancellationError { return true }
        switch error {
        case DomainError.unauthorized:
            return true
        case DomainError.serverRefused(let code, _):
            return isAuthFailure(code: code)
        default:
            return false
        }
    }
}
