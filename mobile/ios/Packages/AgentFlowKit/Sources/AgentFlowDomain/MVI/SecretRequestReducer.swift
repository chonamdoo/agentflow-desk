import Foundation

public enum SecretRequestCardState: Sendable, Equatable {
    case input(SecretRequestFailure?)
    case locked(SecretRequestLock)
    case closed(SecretRequestStatus, SecretRequestFailure?)
    case ended(SecretRequestFailure)
}

public struct SecretRequestState: Sendable, Equatable {
    public internal(set) var sessionId = ""
    public internal(set) var requests: [SecretRequest] = []
    public internal(set) var announcedIds: [String] = []
    public internal(set) var deviceLock: SecretRequestLock?
    public internal(set) var serverLock: SecretRequestLock?
    public internal(set) var failures: [String: SecretRequestFailure] = [:]
    public internal(set) var submittingId: String?
    public internal(set) var generation = 0

    public init() {}

    public var lock: SecretRequestLock? { deviceLock ?? serverLock }

    public var pending: [SecretRequest] { requests.filter { $0.status == .pending } }
    public var settled: [SecretRequest] { requests.filter { $0.status != .pending } }

    public func cardState(for request: SecretRequest) -> SecretRequestCardState {
        let failure = failures[request.id]
        guard request.status == .pending else {
            return .closed(request.status, failure?.endsRequest == true ? failure : nil)
        }
        if let failure, failure.endsRequest { return .ended(failure) }
        if let lock { return .locked(lock) }
        return .input(failure)
    }

    public func acceptsInput(_ requestId: String) -> Bool {
        guard submittingId != requestId, let request = requests.first(where: { $0.id == requestId }),
              case .input = cardState(for: request) else { return false }
        return true
    }

    public var isWaitingForAnswer: Bool {
        pending.contains { acceptsInput($0.id) }
    }
}

public enum SecretRequestIntent: Sendable, Equatable {
    case open(sessionId: String, deviceLock: SecretRequestLock?)
    case close
    case refresh
    case loaded([SecretRequest], generation: Int)
    case loadFailed(SecretRequestFailure, generation: Int)
    case updated(SecretRequestUpdate)
    case submitting(requestId: String)
    case answered(requestId: String, status: SecretRequestStatus)
    case refused(requestId: String, SecretRequestFailure)
}

public enum SecretRequestEffect: Sendable, Equatable {
    case fetch(sessionId: String, generation: Int)
}

public struct SecretRequestReducer: MviReducer {
    public init() {}

    public func reduce(
        state: SecretRequestState,
        intent: SecretRequestIntent
    ) -> ReduceResult<SecretRequestState, SecretRequestEffect> {
        var next = state
        switch intent {
        case .open(let sessionId, let deviceLock):
            if sessionId != state.sessionId {
                next = SecretRequestState()
                next.sessionId = sessionId
                next.generation = state.generation + 1
            }
            next.deviceLock = deviceLock
            return ReduceResult(state: next)

        case .close:
            next = SecretRequestState()
            next.generation = state.generation + 1
            return ReduceResult(state: next)

        case .refresh:
            return fetching(next)

        case .loaded(let requests, let generation):
            guard generation == state.generation else { return ReduceResult(state: state) }
            next.serverLock = nil
            next.announcedIds = []
            next.requests = requests.map { request in
                guard request.status == .pending,
                      let known = state.requests.first(where: { $0.id == request.id }), known.status != .pending else {
                    return request
                }
                var settled = request
                settled.status = known.status
                return settled
            }
            let ids = Set(requests.map(\.id))
            next.failures = state.failures.filter { ids.contains($0.key) }
            return ReduceResult(state: next)

        case .loadFailed(let failure, let generation):
            guard generation == state.generation else { return ReduceResult(state: state) }
            if case .locked(let lock) = failure { next.serverLock = lock }
            return ReduceResult(state: next)

        case .updated(let update):
            guard !state.sessionId.isEmpty, update.sessionId == state.sessionId else { return ReduceResult(state: state) }
            if state.requests.contains(where: { $0.id == update.requestId }) {
                settle(update.requestId, as: update.status, in: &next)
            } else if update.status != .pending {
                next.announcedIds.removeAll { $0 == update.requestId }
            } else if !state.announcedIds.contains(update.requestId) {
                next.announcedIds.append(update.requestId)
            }
            return fetching(next)

        case .submitting(let requestId):
            guard state.submittingId == nil, state.acceptsInput(requestId) else { return ReduceResult(state: state) }
            next.submittingId = requestId
            next.failures[requestId] = nil
            return ReduceResult(state: next)

        case .answered(let requestId, let status):
            guard state.submittingId == requestId else { return ReduceResult(state: state) }
            next.submittingId = nil
            settle(requestId, as: status, in: &next)
            return ReduceResult(state: next)

        case .refused(let requestId, let failure):
            guard state.submittingId == requestId else { return ReduceResult(state: state) }
            next.submittingId = nil
            if case .locked(let lock) = failure {
                next.serverLock = lock
            } else {
                next.failures[requestId] = failure
            }
            if let status = failure.closedStatus { settle(requestId, as: status, in: &next) }
            return fetching(next)
        }
    }

    private func settle(_ requestId: String, as status: SecretRequestStatus, in state: inout SecretRequestState) {
        guard let index = state.requests.firstIndex(where: { $0.id == requestId }),
              state.requests[index].status == .pending else { return }
        state.requests[index].status = status
    }

    private func fetching(_ state: SecretRequestState) -> ReduceResult<SecretRequestState, SecretRequestEffect> {
        guard !state.sessionId.isEmpty, state.deviceLock != .readOnly else { return ReduceResult(state: state) }
        var next = state
        next.generation += 1
        return ReduceResult(state: next, effects: [.fetch(sessionId: next.sessionId, generation: next.generation)])
    }
}
