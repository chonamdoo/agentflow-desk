import Foundation

public struct ApprovalReadToken: Sendable, Hashable {
    public let epoch: Int
}

public struct ApprovalAccessGate: Sendable, Equatable {
    public private(set) var epoch = 0

    public init() {}

    public func begin() -> ApprovalReadToken {
        ApprovalReadToken(epoch: epoch)
    }

    public func isCurrent(_ token: ApprovalReadToken) -> Bool {
        token.epoch == epoch
    }

    public mutating func revoke(_ token: ApprovalReadToken) -> Bool {
        guard isCurrent(token) else { return false }
        invalidate()
        return true
    }

    public mutating func invalidate() {
        epoch += 1
    }
}
