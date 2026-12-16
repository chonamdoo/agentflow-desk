import Foundation

public struct ApprovalReadToken: Sendable, Equatable {
    public let epoch: Int
    public let sequence: Int
}

public struct ApprovalAccessGate: Sendable, Equatable {
    public private(set) var epoch = 0
    public private(set) var settledSequence = 0
    private var lastSequence = 0

    public init() {}

    public mutating func begin() -> ApprovalReadToken {
        lastSequence += 1
        return ApprovalReadToken(epoch: epoch, sequence: lastSequence)
    }

    public func isCurrent(_ token: ApprovalReadToken) -> Bool {
        token.epoch == epoch
    }

    public mutating func settle(_ token: ApprovalReadToken) -> Bool {
        guard isCurrent(token) else { return false }
        settledSequence = max(settledSequence, token.sequence)
        return true
    }

    public mutating func revoke(_ token: ApprovalReadToken) -> Bool {
        guard isCurrent(token), token.sequence > settledSequence else { return false }
        invalidate()
        return true
    }

    public mutating func invalidate() {
        epoch += 1
        settledSequence = lastSequence
    }
}
