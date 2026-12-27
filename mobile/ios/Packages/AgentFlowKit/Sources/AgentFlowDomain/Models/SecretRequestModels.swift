import Foundation

public enum SecretRequestContract {
    public static let templateId = "af.secret.request"
    public static let updatedEvent = "session.secret_request.updated"
    public static let fieldCount = 1...8
}

public enum SecretRequestStatus: String, Sendable, Equatable, CaseIterable {
    case pending
    case saved
    case declined
    case cancelled
    case timedOut = "timed_out"
}

public struct SecretRequestField: Identifiable, Sendable, Equatable {
    public let name: String
    public let label: String
    public let placeholder: String?
    public let isSecret: Bool
    public let isOptional: Bool

    public var id: String { name }

    public init(name: String, label: String, placeholder: String? = nil, isSecret: Bool, isOptional: Bool) {
        self.name = name
        self.label = label
        self.placeholder = placeholder
        self.isSecret = isSecret
        self.isOptional = isOptional
    }
}

public struct SecretRequest: Identifiable, Sendable, Equatable {
    public let id: String
    public let sessionId: String
    public let turnId: String
    public let label: String
    public let reason: String
    public let url: URL?
    public let fields: [SecretRequestField]
    public internal(set) var status: SecretRequestStatus
    public let createdAt: Date?

    public init(
        id: String,
        sessionId: String,
        turnId: String,
        label: String,
        reason: String,
        url: URL? = nil,
        fields: [SecretRequestField],
        status: SecretRequestStatus,
        createdAt: Date? = nil
    ) {
        self.id = id
        self.sessionId = sessionId
        self.turnId = turnId
        self.label = label
        self.reason = reason
        self.url = url
        self.fields = fields
        self.status = status
        self.createdAt = createdAt
    }
}

public struct SecretRequestUpdate: Sendable, Equatable {
    public let sessionId: String
    public let requestId: String
    public let status: SecretRequestStatus

    public init(sessionId: String, requestId: String, status: SecretRequestStatus) {
        self.sessionId = sessionId
        self.requestId = requestId
        self.status = status
    }
}

public struct SecretRequestValues: Sendable, CustomStringConvertible, CustomDebugStringConvertible, CustomReflectable {
    package let plaintext: [String: String]

    public init(_ plaintext: [String: String]) {
        self.plaintext = plaintext
    }

    public var description: String { "SecretRequestValues(<redacted>)" }
    public var debugDescription: String { description }
    public var customMirror: Mirror { Mirror(self, children: []) }
}

public enum SecretRequestAnswer: Sendable {
    case save(SecretRequestValues)
    case decline
}

public enum SecretRequestLock: Sendable, Equatable {
    case notAllowed
    case readOnly
    case replayed
    case settingOff

    public var message: String {
        switch self {
        case .notAllowed: "이 비밀 값은 소유자만 넣을 수 있어요. 소유자의 기기에서 넣어 주세요."
        case .readOnly: "이 기기는 보기만 할 수 있어요. 비밀 값은 허용한 기기에서 넣어 주세요."
        case .replayed: "지난 기록에서 다시 보여 준 요청이에요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."
        case .settingOff: "비밀 값 요청 받기를 꺼 두었어요. 설정의 비밀 값에서 다시 켤 수 있어요."
        }
    }
}

public enum SecretRequestFailure: Sendable, Equatable {
    case locked(SecretRequestLock)
    case alreadyAnswered
    case agentStopped
    case expired
    case notFound
    case invalidValues
    case notSaved
    case unconfirmed

    public init(_ error: any Error, isReadOnly: Bool = false) {
        switch error {
        case DomainError.serverRefused(let code, _):
            self = Self.refused(code: code, isReadOnly: isReadOnly)
        case DomainError.unauthorized, DomainError.noActiveProfile, DomainError.keychainLocked, DomainError.invalidInput,
             DomainError.transportFailure(.hostNotFound, _), DomainError.transportFailure(.hostUnreachable, _),
             DomainError.transportFailure(.tlsFailed, _):
            self = .notSaved
        case DomainError.networkFailure("HTTP 404"):
            self = .notFound
        default:
            self = .unconfirmed
        }
    }

    private static func refused(code: String, isReadOnly: Bool) -> SecretRequestFailure {
        switch code {
        case "owner_required": .locked(.settingOff)
        case "mobile_readonly", "readonly_forbidden": .locked(.readOnly)
        case "forbidden", "project_forbidden": .locked(isReadOnly ? .readOnly : .notAllowed)
        case "already_answered": .alreadyAnswered
        case "agent_stopped": .agentStopped
        case "expired": .expired
        case "not_found", "http_404": .notFound
        case "fields_mismatch", "invalid_value": .invalidValues
        default: .notSaved
        }
    }

    public var closedStatus: SecretRequestStatus? {
        switch self {
        case .agentStopped: .cancelled
        case .expired: .timedOut
        default: nil
        }
    }

    public var endsRequest: Bool {
        switch self {
        case .alreadyAnswered, .agentStopped, .expired, .notFound: true
        case .locked, .invalidValues, .notSaved, .unconfirmed: false
        }
    }

    public var message: String {
        switch self {
        case .locked(let lock): lock.message
        case .alreadyAnswered: "이미 답한 요청이에요. 방금 넣은 값은 저장하지 않았어요."
        case .agentStopped: "AI가 멈춰서 요청이 끝났어요. 방금 넣은 값은 저장하지 않았어요."
        case .expired: "시간이 지나 요청이 끝났어요. 방금 넣은 값은 저장하지 않았어요."
        case .notFound: "요청을 찾지 못했어요. 필요하면 AI에게 다시 요청해 달라고 해 주세요."
        case .invalidValues: "값이 비었거나 너무 길어서 저장하지 못했어요. 값을 다시 넣어 주세요."
        case .notSaved: "저장하지 못했어요. 값을 다시 넣어 주세요."
        case .unconfirmed: "저장됐는지 확인하지 못했어요. 칸이 그대로 있으면 값을 다시 넣어 주세요."
        }
    }
}

public enum SecretRequestCopy {
    public static let cardLabel = "비밀 값 요청"
    public static let save = "보안 저장"
    public static let saving = "저장하는 중…"
    public static let decline = "거절"
    public static let optional = "(선택)"
    public static let terms = "24시간 후 자동 만료 · 암호화 저장"
    public static let openPage = "설정 페이지 열기"
    public static let openPageTitle = "설정 페이지를 열까요?"
    public static let openPageAction = "열기"
    public static let screenCaptured = "화면 녹화·공유 중에는 비밀 값을 입력할 수 없어요."

    public static func openPageMessage(_ url: URL) -> String {
        "브라우저에서 \(url.absoluteString) 주소를 열어요."
    }

    public static func revealLabel(_ field: String) -> String {
        "\(field) 보기"
    }

    public static func outcome(_ status: SecretRequestStatus) -> String {
        switch status {
        case .pending: cardLabel
        case .saved: "보안 저장됨 · 원문 비공개"
        case .declined: "거절됨"
        case .cancelled: "요청 종료됨"
        case .timedOut: "시간 초과"
        }
    }
}

public protocol SecretRequestRepository: Sendable {
    func fetchSecretRequests(sessionId: String) async throws -> [SecretRequest]
    func answerSecretRequest(
        sessionId: String,
        requestId: String,
        answer: SecretRequestAnswer
    ) async throws -> SecretRequestStatus
}
