import AgentFlowDomain
import Foundation

struct HostRequestContext: Sendable, Equatable {
    let profile: RemoteHostProfile
    let token: String?

    func matches(_ current: RemoteHostProfile, token currentToken: String?) -> Bool {
        current.id == profile.id
            && current.baseURL == profile.baseURL
            && current.environmentId == profile.environmentId
            && current.scope == profile.scope
            && currentToken == token
    }
}

extension RemoteProfileStore {
    private func resolveToken(for profileId: String) throws -> String? {
        switch bearerTokenResult(for: profileId) {
        case .found(let token):
            return token
        case .notFound:
            return nil
        case .lockedOrUnavailable(let status):
            throw DomainError.keychainLocked(status)
        }
    }

    func activeRequestContext() async throws -> HostRequestContext {
        guard let profile = await activeProfile() else {
            throw DomainError.noActiveProfile
        }
        let token = try resolveToken(for: profile.id)
        return HostRequestContext(profile: profile, token: token)
    }

    func boundRequestContext(
        for host: RemoteHostProfile, requireWrite: Bool, requireToken: Bool = true
    ) async throws -> HostRequestContext {
        guard let current = await activeProfile(),
              current.id == host.id,
              current.baseURL == host.baseURL,
              current.environmentId == host.environmentId else {
            throw DomainError.noActiveProfile
        }
        let token = try resolveToken(for: host.id)
        guard !requireToken || token?.isEmpty == false else {
            throw DomainError.noActiveProfile
        }
        if requireWrite && (current.scope != .standard || host.scope != .standard) {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 변경할 수 없습니다.")
        }
        try Task.checkCancellation()
        return HostRequestContext(profile: current, token: token)
    }

    func isContextActive(_ context: HostRequestContext) async -> Bool {
        guard let current = await activeProfile() else {
            return false
        }
        switch bearerTokenResult(for: current.id) {
        case .found(let currentToken):
            return context.matches(current, token: currentToken)
        case .notFound:
            return context.matches(current, token: nil)
        case .lockedOrUnavailable:
            return current.id == context.profile.id
                && current.baseURL == context.profile.baseURL
                && current.environmentId == context.profile.environmentId
                && current.scope == context.profile.scope
        }
    }

    func verifyContextActive(_ context: HostRequestContext) async throws {
        guard let current = await activeProfile() else {
            throw DomainError.noActiveProfile
        }
        let currentToken = try resolveToken(for: current.id)
        guard context.matches(current, token: currentToken) else {
            throw DomainError.noActiveProfile
        }
    }

    nonisolated func executeIsolated<T: Sendable>(
        context: HostRequestContext,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        do {
            let result = try await operation(context)
            try await verifyContextActive(context)
            return result
        } catch let domainError as DomainError {
            if case .keychainLocked = domainError {
                throw domainError
            }
            guard await isContextActive(context) else {
                throw DomainError.noActiveProfile
            }
            throw domainError
        } catch {
            guard await isContextActive(context) else {
                throw DomainError.noActiveProfile
            }
            throw error
        }
    }

    nonisolated func executeIsolated<T: Sendable>(
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context = try await activeRequestContext()
        return try await executeIsolated(context: context, operation: operation)
    }
}
