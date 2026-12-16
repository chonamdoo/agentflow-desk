import AgentFlowDomain
import Foundation

struct ComposerUsageState {
    struct Request: Equatable, Sendable {
        let scope: ComposerUsageScope
        fileprivate let id = UUID()

        func load(using repository: any ComposerUsageRepository) async -> ComposerUsage? {
            try? await repository.fetchContextUsage(for: scope)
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
