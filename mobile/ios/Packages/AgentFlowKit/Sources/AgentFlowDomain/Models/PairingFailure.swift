import Foundation

/// How a request failed before any HTTP status came back, read from the platform network error.
public enum TransportFailureKind: String, Sendable, Equatable {
    case hostNotFound
    case hostUnreachable
    case tlsFailed
    case timedOut
    case connectionLost
    case other

    /// True when the request cannot have reached the server, so sending it again is harmless.
    public var requestNeverLeftDevice: Bool {
        switch self {
        case .hostNotFound, .hostUnreachable, .tlsFailed:
            return true
        case .timedOut, .connectionLost, .other:
            return false
        }
    }
}

/// The one reason a pairing attempt stopped. Each case maps to exactly one failure card.
public enum PairingFailureReason: Sendable, Equatable, Hashable {
    case hostNotFound
    case hostUnreachable
    case tlsFailed
    case timedOut
    case codeRejected
    case ticketExpired
    case codeMismatch
    case environmentMismatch
    case responseLost
    case serverRejected(code: String, message: String)
    case other(String)

    public var titleKo: String {
        switch self {
        case .hostNotFound: return "Mac의 Tailscale 주소를 찾을 수 없어요"
        case .hostUnreachable: return "Mac에 연결할 수 없어요"
        case .tlsFailed: return "보안 연결을 만들지 못했어요"
        case .timedOut: return "Mac이 응답하지 않아요"
        case .codeRejected: return "연결 코드가 만료됐거나 이미 사용됐어요"
        case .ticketExpired: return "QR 유효 시간이 지났어요"
        case .codeMismatch: return "코드가 달라 연결을 중단했어요"
        case .environmentMismatch: return "QR과 호스트의 환경이 달라 연결을 중단했어요"
        case .responseLost: return "Mac의 응답을 받지 못했어요"
        case .serverRejected: return "Mac이 연결을 거절했어요"
        case .other: return "연결하지 못했어요"
        }
    }

    public var detailKo: String {
        switch self {
        case .hostNotFound:
            return "휴대폰에서 Tailscale VPN을 켜고 Tailscale 앱에서 MagicDNS(Tailscale DNS 사용)가 켜져 있는지 확인한 뒤 다시 연결해 주세요."
        case .hostUnreachable:
            return "휴대폰이 Mac과 같은 Tailnet에 있어야 해요. Tailscale VPN을 켠 뒤 다시 연결해 주세요."
        case .tlsFailed:
            return "Mac의 HTTPS 인증서를 확인하지 못했어요. 데스크톱에서 Tailscale Serve가 켜져 있는지 확인해 주세요."
        case .timedOut:
            return "Mac이 켜져 있고 잠자기 상태가 아닌지, 휴대폰의 Tailscale VPN이 켜져 있는지 확인해 주세요."
        case .codeRejected, .ticketExpired:
            return "데스크톱에서 새 QR을 띄운 뒤 다시 읽어 주세요."
        case .codeMismatch:
            return "다른 기기가 같은 QR을 읽었을 수 있어요. 데스크톱에서 새 QR을 띄워 처음부터 다시 시작해 주세요."
        case .environmentMismatch:
            return "QR 코드의 환경 정보와 응답한 호스트가 일치하지 않아 연결 코드를 보내지 않았습니다. 데스크톱에서 새 QR을 띄운 뒤 다시 읽어 주세요."
        case .responseLost:
            return "연결 요청은 보냈지만 응답이 끊겼어요. 이미 사용된 코드일 수 있으니 데스크톱에서 새 QR을 띄워 다시 읽어 주세요."
        case .serverRejected(let code, let message):
            return "\(message) (\(code))"
        case .other(let message):
            return message
        }
    }

    var forbidsRetryWithSameQr: Bool {
        switch self {
        case .codeRejected, .ticketExpired, .codeMismatch, .environmentMismatch, .responseLost:
            return true
        case .hostNotFound, .hostUnreachable, .tlsFailed, .timedOut, .serverRejected, .other:
            return false
        }
    }

    /// Failures that show the phone cannot reach the Mac at all.
    public var isHostReachabilityFailure: Bool {
        switch self {
        case .hostNotFound, .hostUnreachable, .tlsFailed, .timedOut:
            return true
        default:
            return false
        }
    }
}

/// Which request of the pairing flow failed.
public enum PairingFailurePhase: Sendable, Equatable {
    case environmentProbe
    case exchange
}

/// A classified pairing failure and whether the single-use exchange code may already be spent.
public struct PairingError: Error, LocalizedError, Sendable, Equatable {
    public let reason: PairingFailureReason
    public let exchangeSent: Bool

    public init(reason: PairingFailureReason, exchangeSent: Bool) {
        self.reason = reason
        self.exchangeSent = exchangeSent
    }

    public var errorDescription: String? { reason.titleKo }

    /// Retrying the same QR is safe only when the exchange code never reached the server.
    public var canRetrySameQr: Bool {
        !exchangeSent && !reason.forbidsRetryWithSameQr
    }

    public static func classify(_ error: Error, phase: PairingFailurePhase) -> PairingError {
        if let pairing = error as? PairingError {
            return pairing
        }
        guard let domain = error as? DomainError else {
            return PairingError(reason: .other(error.localizedDescription), exchangeSent: phase == .exchange)
        }
        switch domain {
        case .transportFailure(let kind, let message):
            return classifyTransport(kind, message: message, phase: phase)
        case .serverRefused(let code, let message):
            return PairingError(reason: reasonForServerCode(code, message: message), exchangeSent: phase == .exchange)
        case .unauthorized:
            let reason: PairingFailureReason = phase == .exchange
                ? .codeRejected
                : .serverRejected(code: "unauthorized", message: domain.localizedDescription)
            return PairingError(reason: reason, exchangeSent: phase == .exchange)
        case .networkFailure(let message):
            let reason: PairingFailureReason = phase == .exchange ? .responseLost : .other(message)
            return PairingError(reason: reason, exchangeSent: phase == .exchange)
        default:
            return PairingError(reason: .other(domain.localizedDescription), exchangeSent: phase == .exchange)
        }
    }

    private static func classifyTransport(
        _ kind: TransportFailureKind,
        message: String,
        phase: PairingFailurePhase
    ) -> PairingError {
        let sent = phase == .exchange && !kind.requestNeverLeftDevice
        switch kind {
        case .hostNotFound:
            return PairingError(reason: .hostNotFound, exchangeSent: false)
        case .hostUnreachable:
            return PairingError(reason: .hostUnreachable, exchangeSent: false)
        case .tlsFailed:
            return PairingError(reason: .tlsFailed, exchangeSent: false)
        case .timedOut:
            return PairingError(reason: sent ? .responseLost : .timedOut, exchangeSent: sent)
        case .connectionLost:
            return PairingError(reason: sent ? .responseLost : .hostUnreachable, exchangeSent: sent)
        case .other:
            return PairingError(reason: sent ? .responseLost : .other(message), exchangeSent: sent)
        }
    }

    private static func reasonForServerCode(_ code: String, message: String) -> PairingFailureReason {
        switch code {
        case "invalid_pair_code":
            return .codeRejected
        case "tailscale_ingress_required":
            return .hostUnreachable
        default:
            return .serverRejected(code: code, message: message)
        }
    }
}

/// What "다시 연결" repeats after a failure that left the QR usable.
public enum PairingRetry: Sendable, Equatable {
    case recheckHost(PendingPairingConfirmation)
    case exchange(PendingPairingConfirmation)

    public var confirmation: PendingPairingConfirmation {
        switch self {
        case .recheckHost(let confirmation), .exchange(let confirmation):
            return confirmation
        }
    }
}
