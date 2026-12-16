import AgentFlowDomain
import Foundation

struct ComposerUsageScope: Hashable, Sendable {
    let hostID: String
    let baseURL: URL
    let environmentID: String?
    let sessionID: String

    init(profile: RemoteHostProfile, sessionID: String) {
        hostID = profile.id
        baseURL = profile.baseURL
        environmentID = profile.environmentId
        self.sessionID = sessionID
    }
}

struct ComposerUsageState {
    struct Request: Equatable, Sendable {
        let scope: ComposerUsageScope
        fileprivate let id = UUID()

        func load(using repository: any ComposerUsageRepository) async -> ComposerUsage? {
            try? await repository.fetchContextUsage(sessionID: scope.sessionID)
        }
    }

    struct Reading {
        let usage: ComposerUsage
        var stale = false
    }

    private var scope: ComposerUsageScope?
    private var pending: Request?
    private var reading: Reading?

    func current(for key: ComposerUsageScope) -> Reading? {
        scope == key ? reading : nil
    }

    mutating func begin(_ key: ComposerUsageScope) -> Request {
        if scope != key {
            scope = key
            reading = nil
        }
        let request = Request(scope: key)
        pending = request
        return request
    }

    mutating func finish(_ request: Request, usage: ComposerUsage?) {
        guard pending == request else { return }
        pending = nil
        if let usage {
            reading = Reading(usage: usage)
        } else {
            reading?.stale = true
        }
    }
}
