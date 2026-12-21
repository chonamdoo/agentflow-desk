import Foundation

public enum PersonalQueryKind: String, Codable, CaseIterable, Sendable, Equatable, Hashable {
    case calendarBusy = "calendar_busy"
    case contactSelected = "contact_selected"

    public var localizedLabelKo: String {
        switch self {
        case .calendarBusy: return "일정 바쁨 시간대"
        case .contactSelected: return "선택한 연락처"
        }
    }
}

public enum PersonalContactField: String, Codable, CaseIterable, Sendable, Equatable, Hashable, Identifiable {
    case displayName = "displayName"
    case phone = "phone"
    case email = "email"
    case organization = "organization"

    public var id: String { rawValue }

    public var localizedLabelKo: String {
        switch self {
        case .displayName: return "이름"
        case .phone: return "전화번호"
        case .email: return "이메일"
        case .organization: return "소속"
        }
    }
}

public struct PersonalCalendarBusyScope: Codable, Sendable, Equatable, Hashable {
    public let timeZone: String
    public let startISO: String
    public let endISO: String
    public let startDate: Date
    public let endDate: Date

    public init(timeZone: String, startISO: String, endISO: String, startDate: Date, endDate: Date) {
        self.timeZone = timeZone
        self.startISO = startISO
        self.endISO = endISO
        self.startDate = startDate
        self.endDate = endDate
    }
}

public struct PersonalContactSelectedScope: Codable, Sendable, Equatable, Hashable {
    public let allowedFields: [PersonalContactField]

    public init(allowedFields: [PersonalContactField]) {
        self.allowedFields = allowedFields
    }
}

public enum PersonalDeviceQueryScope: Sendable, Equatable, Hashable {
    case calendarBusy(PersonalCalendarBusyScope)
    case contactSelected(PersonalContactSelectedScope)
}

public struct PersonalDevicePendingRequest: Identifiable, Sendable, Equatable, Hashable {
    public let requestId: String
    public let deviceId: String
    public let botId: String
    public let conversationId: String
    public let queryKind: PersonalQueryKind
    public let scope: PersonalDeviceQueryScope
    public let expiresAtISO: String
    public let expiresAt: Date?
    public let permissionVersion: Int64

    public var id: String { requestId }

    public init(
        requestId: String,
        deviceId: String,
        botId: String,
        conversationId: String,
        queryKind: PersonalQueryKind,
        scope: PersonalDeviceQueryScope,
        expiresAtISO: String,
        expiresAt: Date?,
        permissionVersion: Int64
    ) {
        self.requestId = requestId
        self.deviceId = deviceId
        self.botId = botId
        self.conversationId = conversationId
        self.queryKind = queryKind
        self.scope = scope
        self.expiresAtISO = expiresAtISO
        self.expiresAt = expiresAt
        self.permissionVersion = permissionVersion
    }

    public func isExpired(at now: Date = Date()) -> Bool {
        guard let expiresAt else { return false }
        return expiresAt <= now
    }
}

public struct PersonalBusyInterval: Sendable, Equatable, Hashable, Comparable, CustomStringConvertible, CustomDebugStringConvertible {
    public let start: Date
    public let end: Date

    public init?(start: Date, end: Date) {
        guard start < end else { return nil }
        self.start = start
        self.end = end
    }

    public static func < (lhs: PersonalBusyInterval, rhs: PersonalBusyInterval) -> Bool {
        if lhs.start != rhs.start { return lhs.start < rhs.start }
        return lhs.end < rhs.end
    }

    public var description: String { "PersonalBusyInterval(redacted)" }
    public var debugDescription: String { "PersonalBusyInterval(redacted)" }
}

public struct PersonalCalendarDescriptor: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let title: String
    public let sourceTitle: String

    public init(id: String, title: String, sourceTitle: String) {
        self.id = id
        self.title = title
        self.sourceTitle = sourceTitle
    }
}

public enum PersonalCalendarAuthorizationState: String, Sendable, Equatable, Hashable {
    case fullAccess
    case writeOnly
    case limited
    case denied
    case restricted
    case notDetermined

    public var canReadBusyIntervals: Bool {
        self == .fullAccess || self == .limited
    }

    public var localizedLabelKo: String {
        switch self {
        case .fullAccess: return "전체 접근 허용"
        case .writeOnly: return "추가 전용 (읽기 불가)"
        case .limited: return "일부 접근 허용"
        case .denied: return "접근 거부됨"
        case .restricted: return "기기 정책으로 제한됨"
        case .notDetermined: return "권한 미확인"
        }
    }

    public var guidanceKo: String {
        switch self {
        case .fullAccess:
            return "승인한 캘린더와 기간의 일정 유무 시간 구간만 읽습니다. 제목·메모·장소는 읽지 않습니다."
        case .writeOnly:
            return "현재 일정 추가 전용 권한입니다. 바쁨 시간대를 조회하려면 iOS 설정에서 캘린더 전체 접근을 허용하세요."
        case .limited:
            return "일부 캘린더만 허용된 상태입니다. 선택한 캘린더 범위의 시간 구간만 조회합니다."
        case .denied:
            return "캘린더 접근이 거부되었습니다. iOS 설정에서 권한을 허용하기 전까지 일정 조회를 수행하지 않습니다."
        case .restricted:
            return "화면 시간 또는 기기 관리 정책으로 캘린더 접근이 제한되어 있습니다."
        case .notDetermined:
            return "캘린더 권한이 아직 확인되지 않았습니다. 요청 시 권한을 요청합니다."
        }
    }
}

public struct PersonalRawContactCandidate: Sendable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    public let displayName: String?
    public let phone: String?
    public let email: String?
    public let organization: String?

    public init(
        displayName: String? = nil,
        phone: String? = nil,
        email: String? = nil,
        organization: String? = nil
    ) {
        self.displayName = displayName
        self.phone = phone
        self.email = email
        self.organization = organization
    }

    public var description: String { "PersonalRawContactCandidate(redacted)" }
    public var debugDescription: String { "PersonalRawContactCandidate(redacted)" }
}

public struct PersonalSelectedContactPayload: Sendable, Equatable, Hashable, CustomStringConvertible, CustomDebugStringConvertible {
    public let fields: [PersonalContactField: String]

    public init(fields: [PersonalContactField: String]) {
        self.fields = fields
    }

    public var isEmpty: Bool { fields.isEmpty }

    public var sortedFieldKeys: [PersonalContactField] {
        PersonalContactField.allCases.filter { fields[$0] != nil }
    }

    public var description: String { "PersonalSelectedContactPayload(fieldCount:\(fields.count))" }
    public var debugDescription: String { "PersonalSelectedContactPayload(fieldCount:\(fields.count))" }
}

public enum PersonalContactPickerOutcome: Sendable, Equatable {
    case selected(PersonalSelectedContactPayload)
    case cancelled
    case noMatchingFields
    case restricted
    case denied
    case unavailable
}

public enum PersonalDeviceDecision: String, Codable, Sendable, Equatable {
    case accepted = "accepted"
    case denied = "denied"
}

public enum PersonalDeviceResponsePayload: Sendable, Equatable {
    case calendarBusy([PersonalBusyInterval])
    case contactSelected(PersonalSelectedContactPayload)
}

public struct PersonalDevicePresenceState: Sendable, Equatable {
    public let deviceId: String
    public let online: Bool
    public let supportedKinds: [PersonalQueryKind]

    public init(deviceId: String, online: Bool, supportedKinds: [PersonalQueryKind]) {
        self.deviceId = deviceId
        self.online = online
        self.supportedKinds = supportedKinds
    }
}

public struct PersonalDeviceRespondOutcome: Sendable, Equatable {
    public let recorded: Bool
    public let requestId: String
    public let status: String

    public init(recorded: Bool, requestId: String, status: String) {
        self.recorded = recorded
        self.requestId = requestId
        self.status = status
    }
}

public enum PersonalActionKind: String, Codable, CaseIterable, Sendable, Equatable, Hashable {
    case mailSend = "mail.send"
    case channelSend = "channel.send"
    case calendarCreate = "calendar.create"

    public var localizedLabelKo: String {
        switch self {
        case .mailSend: return "메일 발송"
        case .channelSend: return "메신저 전송"
        case .calendarCreate: return "일정 생성"
        }
    }
}

public enum PersonalActionState: String, Sendable, Equatable, Hashable {
    case proposed = "proposed"
    case pendingApproval = "pending_approval"
    case approved = "approved"
    case claimed = "claimed"
    case succeeded = "succeeded"
    case failedConfirmed = "failed_confirmed"
    case outcomeUncertain = "outcome_uncertain"
    case rejected = "rejected"
    case expired = "expired"
    case revoked = "revoked"
    case unknown = "unknown"

    public init(wire: String) {
        self = Self(rawValue: wire) ?? .unknown
    }

    public var isActionable: Bool {
        self == .pendingApproval
    }

    public var isTerminalOrResolved: Bool {
        switch self {
        case .approved, .claimed, .succeeded, .failedConfirmed, .outcomeUncertain, .rejected, .expired, .revoked:
            return true
        case .proposed, .pendingApproval, .unknown:
            return false
        }
    }

    public var localizedLabelKo: String {
        switch self {
        case .proposed: return "초안 제안됨"
        case .pendingApproval: return "승인 대기"
        case .approved: return "승인됨"
        case .claimed: return "실행 예약됨"
        case .succeeded: return "완료됨"
        case .failedConfirmed: return "실패 확인됨"
        case .outcomeUncertain: return "결과 확인 필요"
        case .rejected: return "거절됨"
        case .expired: return "만료됨"
        case .revoked: return "권한 철회됨"
        case .unknown: return "상태 확인 필요"
        }
    }
}

public struct PersonalActionRecord: Identifiable, Sendable, Equatable, Hashable, CustomStringConvertible, CustomDebugStringConvertible {
    public let actionId: String
    public let approvalId: String?
    public let owner: String
    public let deviceScope: String
    public let botId: String
    public let conversationId: String
    public let connectionId: String
    public let connectorId: String
    public let serviceKind: String
    public let accountId: String
    public let actionKind: PersonalActionKind?
    public let rawActionKind: String
    public let state: PersonalActionState
    public let rawState: String
    public let canonicalPayloadSha256: String
    public let effectFingerprint: String
    public let effectId: String
    public let permissionVersion: Int64
    public let policyEpoch: Int64
    public let expiresAtMs: Int64
    public let confirmRepeat: Bool
    public let targetRef: String
    public let previewSummaryLines: [String]
    public let approvedAtMs: Int64?
    public let approvedBy: String?
    public let approvedDevice: String?
    public let claimedAtMs: Int64?
    public let dispatchAttemptedAtMs: Int64?
    public let completedAtMs: Int64?
    public let outcomeCode: String?
    public let externalRef: String?
    public let externalLink: String?
    public let confirmedStart: String?
    public let confirmedEnd: String?
    public let createdAtMs: Int64
    public let updatedAtMs: Int64

    public var id: String { actionId }

    public init(
        actionId: String,
        approvalId: String?,
        owner: String,
        deviceScope: String,
        botId: String,
        conversationId: String,
        connectionId: String,
        connectorId: String,
        serviceKind: String,
        accountId: String,
        actionKind: PersonalActionKind?,
        rawActionKind: String,
        state: PersonalActionState,
        rawState: String,
        canonicalPayloadSha256: String,
        effectFingerprint: String,
        effectId: String,
        permissionVersion: Int64,
        policyEpoch: Int64,
        expiresAtMs: Int64,
        confirmRepeat: Bool,
        targetRef: String,
        previewSummaryLines: [String],
        approvedAtMs: Int64?,
        approvedBy: String?,
        approvedDevice: String?,
        claimedAtMs: Int64? = nil,
        dispatchAttemptedAtMs: Int64? = nil,
        completedAtMs: Int64?,
        outcomeCode: String?,
        externalRef: String?,
        externalLink: String? = nil,
        confirmedStart: String? = nil,
        confirmedEnd: String? = nil,
        createdAtMs: Int64,
        updatedAtMs: Int64
    ) {
        self.actionId = actionId
        self.approvalId = approvalId
        self.owner = owner
        self.deviceScope = deviceScope
        self.botId = botId
        self.conversationId = conversationId
        self.connectionId = connectionId
        self.connectorId = connectorId
        self.serviceKind = serviceKind
        self.accountId = accountId
        self.actionKind = actionKind
        self.rawActionKind = rawActionKind
        self.state = state
        self.rawState = rawState
        self.canonicalPayloadSha256 = canonicalPayloadSha256
        self.effectFingerprint = effectFingerprint
        self.effectId = effectId
        self.permissionVersion = permissionVersion
        self.policyEpoch = policyEpoch
        self.expiresAtMs = expiresAtMs
        self.confirmRepeat = confirmRepeat
        self.targetRef = targetRef
        self.previewSummaryLines = previewSummaryLines
        self.approvedAtMs = approvedAtMs
        self.approvedBy = approvedBy
        self.approvedDevice = approvedDevice
        self.claimedAtMs = claimedAtMs
        self.dispatchAttemptedAtMs = dispatchAttemptedAtMs
        self.completedAtMs = completedAtMs
        self.outcomeCode = outcomeCode
        self.externalRef = externalRef
        self.externalLink = externalLink
        self.confirmedStart = confirmedStart
        self.confirmedEnd = confirmedEnd
        self.createdAtMs = createdAtMs
        self.updatedAtMs = updatedAtMs
    }

    public func matchesApprovalBinding(_ other: PersonalActionRecord) -> Bool {
        actionId == other.actionId
            && approvalId == other.approvalId
            && canonicalPayloadSha256 == other.canonicalPayloadSha256
            && permissionVersion == other.permissionVersion
            && effectId == other.effectId
            && accountId == other.accountId
            && connectionId == other.connectionId
    }

    public func isExpired(at now: Date = Date()) -> Bool {
        Int64(now.timeIntervalSince1970 * 1000) >= expiresAtMs
    }

    public func canExecute(at now: Date = Date()) -> Bool {
        rawState == PersonalActionState.pendingApproval.rawValue
            && approvedAtMs != nil
            && approvalId?.isEmpty == false
            && !isExpired(at: now)
    }

    public var needsReconcile: Bool {
        state == .outcomeUncertain
    }

    public var description: String { "PersonalActionRecord(id:\(actionId),state:\(rawState))" }
    public var debugDescription: String { "PersonalActionRecord(id:\(actionId),state:\(rawState))" }
}

public struct PersonalActionExecutionOutcome: Sendable, Equatable {
    public let ok: Bool
    public let reconcileRequired: Bool
    public let state: PersonalActionState
    public let rawState: String
    public let actionId: String
    public let effectId: String
    public let externalRef: String?
    public let externalLink: String?
    public let confirmedStart: String?
    public let confirmedEnd: String?
    public let outcomeCode: String?
    public let action: PersonalActionRecord
    public let httpStatus: Int

    public init(
        ok: Bool,
        reconcileRequired: Bool,
        state: PersonalActionState,
        rawState: String,
        actionId: String,
        effectId: String,
        externalRef: String?,
        externalLink: String?,
        confirmedStart: String?,
        confirmedEnd: String?,
        outcomeCode: String?,
        action: PersonalActionRecord,
        httpStatus: Int
    ) {
        self.ok = ok
        self.reconcileRequired = reconcileRequired
        self.state = state
        self.rawState = rawState
        self.actionId = actionId
        self.effectId = effectId
        self.externalRef = externalRef
        self.externalLink = externalLink
        self.confirmedStart = confirmedStart
        self.confirmedEnd = confirmedEnd
        self.outcomeCode = outcomeCode
        self.action = action
        self.httpStatus = httpStatus
    }
}

public struct PersonalActionReconciliationOutcome: Sendable, Equatable {
    public let reconciled: Bool
    public let state: PersonalActionState
    public let rawState: String
    public let actionId: String
    public let effectId: String
    public let externalRef: String?
    public let externalLink: String?
    public let confirmedStart: String?
    public let confirmedEnd: String?
    public let outcomeCode: String?
    public let action: PersonalActionRecord
    public let httpStatus: Int

    public init(
        reconciled: Bool,
        state: PersonalActionState,
        rawState: String,
        actionId: String,
        effectId: String,
        externalRef: String?,
        externalLink: String?,
        confirmedStart: String?,
        confirmedEnd: String?,
        outcomeCode: String?,
        action: PersonalActionRecord,
        httpStatus: Int
    ) {
        self.reconciled = reconciled
        self.state = state
        self.rawState = rawState
        self.actionId = actionId
        self.effectId = effectId
        self.externalRef = externalRef
        self.externalLink = externalLink
        self.confirmedStart = confirmedStart
        self.confirmedEnd = confirmedEnd
        self.outcomeCode = outcomeCode
        self.action = action
        self.httpStatus = httpStatus
    }
}

public struct PersonalActionAuditEntry: Identifiable, Sendable, Equatable, Hashable {
    public let auditId: String
    public let actionId: String
    public let effectId: String
    public let eventKind: String
    public let actor: String
    public let deviceId: String
    public let recordedAtMs: Int64
    public let actionKind: String
    public let connectionId: String
    public let targetRef: String
    public let outcome: String
    public let outcomeCode: String
    public let externalRef: String?
    public let permissionVersion: Int64

    public var id: String { auditId }

    public init(
        auditId: String,
        actionId: String,
        effectId: String,
        eventKind: String,
        actor: String,
        deviceId: String,
        recordedAtMs: Int64,
        actionKind: String,
        connectionId: String,
        targetRef: String,
        outcome: String,
        outcomeCode: String,
        externalRef: String?,
        permissionVersion: Int64
    ) {
        self.auditId = auditId
        self.actionId = actionId
        self.effectId = effectId
        self.eventKind = eventKind
        self.actor = actor
        self.deviceId = deviceId
        self.recordedAtMs = recordedAtMs
        self.actionKind = actionKind
        self.connectionId = connectionId
        self.targetRef = targetRef
        self.outcome = outcome
        self.outcomeCode = outcomeCode
        self.externalRef = externalRef
        self.permissionVersion = permissionVersion
    }
}

public enum PersonalCapabilityState: String, Sendable, Equatable, Hashable {
    case available
    case unavailable
    case unverified
}

public struct PersonalCapabilitiesSnapshot: Sendable, Equatable, Hashable {
    public let schemaVerified: Bool
    public let connectorRead: PersonalCapabilityState
    public let webRead: PersonalCapabilityState
    public let webHandoff: PersonalCapabilityState
    public let deviceQuery: PersonalCapabilityState
    public let assistAction: PersonalCapabilityState

    public static let unverified = PersonalCapabilitiesSnapshot(
        schemaVerified: false,
        connectorRead: .unverified,
        webRead: .unverified,
        webHandoff: .unverified,
        deviceQuery: .unverified,
        assistAction: .unverified
    )

    public init(
        schemaVerified: Bool,
        connectorRead: PersonalCapabilityState,
        webRead: PersonalCapabilityState,
        webHandoff: PersonalCapabilityState,
        deviceQuery: PersonalCapabilityState,
        assistAction: PersonalCapabilityState
    ) {
        self.schemaVerified = schemaVerified
        self.connectorRead = connectorRead
        self.webRead = webRead
        self.webHandoff = webHandoff
        self.deviceQuery = deviceQuery
        self.assistAction = assistAction
    }
}

public struct PersonalConnectionAccessSummary: Identifiable, Sendable, Equatable, Hashable {
    public let id: String
    public let label: String
    public let serviceKind: String
    public let readStatusLabelKo: String
    public let approvalStatusLabelKo: String
    public let isHealthy: Bool

    public init(
        id: String,
        label: String,
        serviceKind: String,
        readStatusLabelKo: String,
        approvalStatusLabelKo: String,
        isHealthy: Bool
    ) {
        self.id = id
        self.label = label
        self.serviceKind = serviceKind
        self.readStatusLabelKo = readStatusLabelKo
        self.approvalStatusLabelKo = approvalStatusLabelKo
        self.isHealthy = isHealthy
    }
}

public enum PersonalWebHandoffSessionState: String, Sendable, Equatable, Hashable {
    case ownerHostRequired
    case pending
    case ownerExclusiveControl
    case active
    case expired
    case revoked
    case unavailable

    public var isServerVerifiedActive: Bool {
        self == .active
    }

    public var localizedLabelKo: String {
        switch self {
        case .ownerHostRequired: return "소유자 호스트 화면에서 계속"
        case .pending: return "로그인 인계 대기"
        case .ownerExclusiveControl: return "소유자 직접 조작 중"
        case .active: return "서버 인증 확인됨"
        case .expired: return "세션 만료됨"
        case .revoked: return "세션 철회됨"
        case .unavailable: return "인계 기능 비활성"
        }
    }
}

public struct PersonalWebHandoffStatus: Sendable, Equatable, Hashable {
    public let state: PersonalWebHandoffSessionState
    public let webSessionId: String?
    public let siteId: String?
    public let origin: String?
    public let accountId: String?
    public let persistenceMode: String?
    public let observedAt: String?
    public let guidanceKo: String

    public init(
        state: PersonalWebHandoffSessionState,
        webSessionId: String? = nil,
        siteId: String? = nil,
        origin: String? = nil,
        accountId: String? = nil,
        persistenceMode: String? = nil,
        observedAt: String? = nil,
        guidanceKo: String
    ) {
        self.state = state
        self.webSessionId = webSessionId
        self.siteId = siteId
        self.origin = origin
        self.accountId = accountId
        self.persistenceMode = persistenceMode
        self.observedAt = observedAt
        self.guidanceKo = guidanceKo
    }

    public static func ownerHostGuidance(
        capability: PersonalCapabilityState,
        webSessionId: String? = nil
    ) -> PersonalWebHandoffStatus {
        switch capability {
        case .available:
            return PersonalWebHandoffStatus(
                state: .ownerHostRequired,
                webSessionId: webSessionId,
                guidanceKo: "이 기기는 보호된 직접 웹 로그인 인계를 지원하지 않습니다. 소유자 데스크톱 화면에서 로그인을 완료한 뒤 서버 상태를 다시 확인하세요."
            )
        case .unavailable, .unverified:
            return PersonalWebHandoffStatus(
                state: .unavailable,
                webSessionId: webSessionId,
                guidanceKo: "서버에서 웹 로그인 인계가 활성화되지 않았거나 권한이 확인되지 않았습니다. 소유자 호스트 화면에서 설정을 확인하세요."
            )
        }
    }
}

public struct PersonalDeviceBoundaryKey: Sendable, Equatable, Hashable {
    public let profileId: String?
    public let environmentId: String?
    public let baseURL: String?
    public let scope: MobileScope?
    public let pairedGeneration: UInt64
    public let requiresRepair: Bool

    public init(
        profileId: String?,
        environmentId: String?,
        baseURL: String?,
        scope: MobileScope?,
        pairedGeneration: UInt64,
        requiresRepair: Bool
    ) {
        self.profileId = profileId
        self.environmentId = environmentId
        self.baseURL = baseURL
        self.scope = scope
        self.pairedGeneration = pairedGeneration
        self.requiresRepair = requiresRepair
    }

    public init(_ state: ConnectionState) {
        let profile = state.activeProfile
        self.profileId = profile?.id
        self.environmentId = profile?.environmentId
        self.baseURL = profile?.baseURL.absoluteString
        self.scope = profile?.scope
        self.pairedGeneration = state.pairedGeneration
        self.requiresRepair = state.requiresRepair
    }

    public var isStandardVerified: Bool {
        profileId != nil && !requiresRepair && scope == .standard
    }

    public var isReadOnly: Bool {
        profileId != nil && !requiresRepair && scope == .readonly
    }
}

public struct PersonalResponseToken: Sendable, Equatable, Hashable {
    public let epoch: Int
}

public enum PersonalDiscardReason: String, Sendable, Equatable {
    case permissionRevoked
    case sceneBackgrounded
    case deviceDisconnected
    case hostSwitched
    case timedOut
    case scopeBlocked
}

public enum PersonalScenePhase: Sendable, Equatable {
    case active
    case inactive
    case background
}

public struct PersonalResponseGate: Sendable, Equatable {
    public private(set) var epoch: Int = 0
    public private(set) var lastDiscardReason: PersonalDiscardReason?

    public init() {}

    public func begin() -> PersonalResponseToken {
        PersonalResponseToken(epoch: epoch)
    }

    public func isCurrent(_ token: PersonalResponseToken) -> Bool {
        token.epoch == epoch
    }

    public mutating func recordDiscard(_ reason: PersonalDiscardReason) {
        lastDiscardReason = reason
    }

    public mutating func invalidate(reason: PersonalDiscardReason) {
        epoch += 1
        lastDiscardReason = reason
    }
}
