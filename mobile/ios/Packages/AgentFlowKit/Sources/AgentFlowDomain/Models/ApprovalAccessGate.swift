import Foundation

public struct ApprovalReadToken: Sendable, Hashable {
    public let epoch: Int
}

public struct ApprovalDraftKey: Sendable, Hashable {
    public let host: String
    public let requestId: String
    public let payloadSha256: String
    public let actionKey: String?

    public init(approval: ApprovalRequest) {
        host = approval.sessionTool.map {
            [$0.host.id, $0.host.environmentId ?? "", $0.host.baseURL.absoluteString].joined(separator: "\u{1F}")
        } ?? ""
        requestId = approval.id
        payloadSha256 = approval.payloadSha256
        actionKey = approval.runAction?.action.actionKey
    }
}

public struct InboxBoundaryTracker: Sendable, Equatable {
    public private(set) var key: String

    public init(_ state: ConnectionState) {
        key = Self.key(for: state)
    }

    public mutating func observe(_ state: ConnectionState) -> Bool {
        let next = Self.key(for: state)
        defer { key = next }
        return next != key
    }

    public static func key(for state: ConnectionState) -> String {
        let profile = state.activeProfile
        return [
            profile?.id ?? "", profile?.environmentId ?? "", profile?.baseURL.absoluteString ?? "",
            profile.map { "\($0.scope)" } ?? "", "\(state.pairedGeneration)", "\(state.requiresRepair)"
        ].joined(separator: "\u{1F}")
    }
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
