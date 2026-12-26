import Foundation

public enum OutboundSendResult: Sendable, Equatable {
    case sent(deliveredAt: String? = nil)
    case notSent(reason: String, retryApprovalId: String? = nil)
    case unknown(reason: String? = nil)
    case unanswered
    case refused(reason: String)
}

public enum OutboundSendPhase: Sendable, Equatable {
    case approving
    case confirming(ApprovalRefusal)
    case sending
    case settled(OutboundSendResult)
}

public struct OutboundSendCard: Sendable, Equatable {
    public let approval: ApprovalRequest
    public let phase: OutboundSendPhase
    public let attempt: Int
    public let isCheck: Bool

    public init(approval: ApprovalRequest, phase: OutboundSendPhase, attempt: Int = 0, isCheck: Bool = false) {
        self.approval = approval
        self.phase = phase
        self.attempt = attempt
        self.isCheck = isCheck
    }

    public var result: OutboundSendResult? {
        if case .settled(let result) = phase { return result }
        return nil
    }

    public var isRefused: Bool {
        if case .refused? = result { return true }
        return false
    }

    public var retryApprovalId: String? {
        if case .notSent(_, let retryApprovalId)? = result { return retryApprovalId }
        return nil
    }
}

public protocol OutboundSendRepository: Sendable {
    func send(_ approval: ApprovalRequest, host: RemoteHostProfile) async throws -> OutboundSendResult
}

public struct HandledApprovalsRevision: Sendable, Equatable {
    public let acceptedMessages: [String: String]
    public let settledSendCount: Int
}

extension InboxState {
    public var handledRevision: HandledApprovalsRevision {
        HandledApprovalsRevision(acceptedMessages: acceptedMessages, settledSendCount: settledSendCount)
    }
}
