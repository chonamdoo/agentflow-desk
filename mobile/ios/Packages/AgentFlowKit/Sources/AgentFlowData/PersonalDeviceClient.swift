import AgentFlowDomain
import Foundation

public struct PersonalOverviewPayload: Sendable, Equatable {
    public let capabilities: PersonalCapabilitiesSnapshot
    public let connections: [PersonalConnectionAccessSummary]
    public let pendingQueries: [PersonalDevicePendingRequest]
    public let actions: [PersonalActionRecord]
    public let webHandoffStatus: PersonalWebHandoffStatus
    public let deviceId: String?

    public init(
        capabilities: PersonalCapabilitiesSnapshot,
        connections: [PersonalConnectionAccessSummary],
        pendingQueries: [PersonalDevicePendingRequest],
        actions: [PersonalActionRecord],
        webHandoffStatus: PersonalWebHandoffStatus,
        deviceId: String?
    ) {
        self.capabilities = capabilities
        self.connections = connections
        self.pendingQueries = pendingQueries
        self.actions = actions
        self.webHandoffStatus = webHandoffStatus
        self.deviceId = deviceId
    }
}

public protocol PersonalDeviceClientProtocol: Sendable {
    func fetchOverview(webSessionId: String?) async throws -> PersonalOverviewPayload
    func updatePresence(
        online: Bool,
        supportedKinds: [PersonalQueryKind],
        ttlSecs: UInt64
    ) async throws -> PersonalDevicePresenceState
    func fetchPendingQueries() async throws -> (deviceId: String, requests: [PersonalDevicePendingRequest])
    func respondToQuery(
        request: PersonalDevicePendingRequest,
        decision: PersonalDeviceDecision,
        payload: PersonalDeviceResponsePayload?
    ) async throws -> PersonalDeviceRespondOutcome
    func fetchPersonalActions() async throws -> [PersonalActionRecord]
    func fetchPersonalAction(actionId: String) async throws -> PersonalActionRecord
    func fetchPersonalActionAudit(actionId: String) async throws -> [PersonalActionAuditEntry]
    func approvePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionRecord
    func executePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionExecutionOutcome
    func reconcilePersonalAction(actionId: String, providerResultId: String?) async throws -> PersonalActionReconciliationOutcome
    func rejectPersonalAction(actionId: String, reason: String?) async throws -> PersonalActionRecord
    func fetchWebHandoffStatus(
        sessionId: String?,
        capability: PersonalCapabilityState
    ) async throws -> PersonalWebHandoffStatus
}

private enum PersonalJSONValue: Decodable, Sendable {
    case string(String)
    case int(Int)
    case double(Double)
    case bool(Bool)
    case array([PersonalJSONValue])
    case object([String: PersonalJSONValue])
    case null

    init(from decoder: any Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Int.self) {
            self = .int(value)
        } else if let value = try? container.decode(Double.self) {
            self = .double(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([PersonalJSONValue].self) {
            self = .array(value)
        } else if let value = try? container.decode([String: PersonalJSONValue].self) {
            self = .object(value)
        } else {
            self = .null
        }
    }
}

private struct PersonalSnapshotCapabilitiesDTO: Decodable, Sendable {
    struct CapabilitiesDTO: Decodable, Sendable {
        struct ItemDTO: Decodable, Sendable {
            let state: String?
            let reason: String?
        }
        let schema: Int?
        let items: [String: ItemDTO]?
    }
    let capabilities: CapabilitiesDTO?
}

private struct DevicePresenceRequestDTO: Encodable, Sendable {
    let online: Bool
    let supportedKinds: [String]
    let ttlSecs: UInt64
}

private struct DevicePresenceResponseDTO: Decodable, Sendable {
    let deviceId: String
    let online: Bool
    let supportedKinds: [String]
}

private struct PendingDeviceQueriesResponseDTO: Decodable, Sendable {
    struct CalendarScopeDTO: Decodable, Sendable {
        let timeZone: String
        let start: String
        let end: String
    }

    struct ContactScopeDTO: Decodable, Sendable {
        let allowedFields: [String]
    }

    struct ItemDTO: Decodable, Sendable {
        let requestId: String
        let deviceId: String
        let botId: String
        let conversationId: String
        let queryKind: String
        let scope: PersonalJSONValue
        let expiresAt: String
        let permissionVersion: Int64
    }

    let deviceId: String
    let requests: [ItemDTO]
}

private struct DeviceBusyIntervalDTO: Encodable, Sendable {
    let start: String
    let end: String
}

private struct DeviceCalendarBusyPayloadDTO: Encodable, Sendable {
    let busy: [DeviceBusyIntervalDTO]
}

private struct DeviceContactPayloadDTO: Encodable, Sendable {
    let contact: [String: String]
}

private struct DeviceRespondCalendarRequestDTO: Encodable, Sendable {
    let requestId: String
    let deviceId: String
    let permissionVersion: Int64
    let decision: String
    let payload: DeviceCalendarBusyPayloadDTO?
}

private struct DeviceRespondContactRequestDTO: Encodable, Sendable {
    let requestId: String
    let deviceId: String
    let permissionVersion: Int64
    let decision: String
    let payload: DeviceContactPayloadDTO?
}

private struct DeviceRespondDeniedRequestDTO: Encodable, Sendable {
    let requestId: String
    let deviceId: String
    let permissionVersion: Int64
    let decision: String
}

private struct DeviceRespondResponseDTO: Decodable, Sendable {
    let recorded: Bool
    let requestId: String
    let status: String
}

private struct PersonalActionSummaryDTO: Decodable, Sendable {
    let actionId: String
    let approvalId: String?
    let owner: String
    let deviceScope: String
    let botId: String
    let conversationId: String
    let connectionId: String
    let connectorId: String
    let serviceKind: String
    let accountId: String
    let actionKind: String
    let state: String
    let canonicalPayloadSha256: String
    let effectFingerprint: String
    let effectId: String
    let permissionVersion: Int64
    let policyEpoch: Int64
    let expiresAt: Int64
    let confirmRepeat: Bool
    let targetRef: String
    let preview: PersonalJSONValue?
    let approvedAt: Int64?
    let approvedBy: String?
    let approvedDevice: String?
    let claimedAt: Int64?
    let dispatchAttemptedAt: Int64?
    let completedAt: Int64?
    let outcomeCode: String?
    let externalRef: String?
    let externalLink: String?
    let confirmedStart: String?
    let confirmedEnd: String?
    let createdAt: Int64
    let updatedAt: Int64
}

private struct PersonalActionsListResponseDTO: Decodable, Sendable {
    let actions: [PersonalActionSummaryDTO]
}

private struct PersonalActionSingleResponseDTO: Decodable, Sendable {
    let action: PersonalActionSummaryDTO
}

private struct PersonalBoundDecisionDTO: Encodable, Sendable {
    let approvalId: String
    let canonicalPayloadSha256: String
    let permissionVersion: Int64
    let effectId: String
}

private struct PersonalReconcileRequestDTO: Encodable, Sendable {
    let providerResultId: String?

    enum CodingKeys: String, CodingKey {
        case providerResultId
    }

    func encode(to encoder: Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        if let providerResultId {
            try container.encode(providerResultId, forKey: .providerResultId)
        }
    }
}

private struct PersonalActionResultDTO: Decodable, Sendable {
    let state: String
    let actionId: String
    let effectId: String
    let externalRef: String?
    let externalLink: String?
    let confirmedStart: String?
    let confirmedEnd: String?
    let outcomeCode: String?
    let action: PersonalActionSummaryDTO
    let ok: Bool?
    let reconcileRequired: Bool?
    let reconciled: Bool?
}

private struct PersonalActionApproveResponseDTO: Decodable, Sendable {
    let approved: Bool
    let action: PersonalActionSummaryDTO
}

private struct PersonalActionRejectRequestDTO: Encodable, Sendable {
    let reason: String?
}

private struct PersonalActionRejectResponseDTO: Decodable, Sendable {
    let rejected: Bool
    let action: PersonalActionSummaryDTO
}

private struct PersonalActionAuditRecordDTO: Decodable, Sendable {
    let auditId: String
    let actionId: String
    let effectId: String
    let eventKind: String
    let actor: String
    let deviceId: String
    let recordedAt: Int64
    let actionKind: String
    let connectionId: String
    let targetRef: String
    let outcome: String
    let outcomeCode: String
    let externalRef: String?
    let permissionVersion: Int64
}

private struct PersonalActionAuditListResponseDTO: Decodable, Sendable {
    let audit: [PersonalActionAuditRecordDTO]
}

private struct WebHandoffSessionStatusDTO: Decodable, Sendable {
    let ok: Bool
    let webSessionId: String
    let botId: String
    let siteId: String
    let origin: String
    let accountId: String
    let persistenceMode: String
    let status: String
    let expiresAtMs: Int64?
    let version: Int64
    let observedAt: String
}

public final class LivePersonalDeviceClient: PersonalDeviceClientProtocol, Sendable {
    private let api: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let boundHost: RemoteHostProfile?

    public init(
        api: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        boundHost: RemoteHostProfile? = nil
    ) {
        self.api = api
        self.profileStore = profileStore
        self.boundHost = boundHost
    }

    public func fetchOverview(webSessionId: String?) async throws -> PersonalOverviewPayload {
        try await execute(requireStandard: false) { context in
            let snapshot: PersonalSnapshotCapabilitiesDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            let capabilities = Self.mapCapabilities(snapshot.capabilities)
            let connectorsDTO: ConnectorsListResponseDTO? = try await OptionalRead.value {
                try await api.get(
                    baseURL: context.profile.baseURL,
                    path: "/api/connectors",
                    bearerToken: context.token,
                    cachePolicy: .reloadIgnoringLocalCacheData
                )
            }
            let isStandard = context.profile.scope == .standard
            var pendingQueries: [PersonalDevicePendingRequest] = []
            var deviceId: String?
            if isStandard {
                do {
                    let pendingResponse: PendingDeviceQueriesResponseDTO = try await api.get(
                        baseURL: context.profile.baseURL,
                        path: "/api/personal-connections/device/pending",
                        bearerToken: context.token,
                        cachePolicy: .reloadIgnoringLocalCacheData
                    )
                    deviceId = pendingResponse.deviceId
                    pendingQueries = pendingResponse.requests.compactMap(Self.mapPendingRequest)
                } catch let error as DomainError {
                    if case .unauthorized = error { throw error }
                    if capabilities.deviceQuery == .available { throw error }
                }
            }
            var actions: [PersonalActionRecord] = []
            if isStandard && capabilities.assistAction == .available {
                do {
                    let actionsResponse: PersonalActionsListResponseDTO = try await api.get(
                        baseURL: context.profile.baseURL,
                        path: "/api/personal-connections/actions",
                        bearerToken: context.token,
                        cachePolicy: .reloadIgnoringLocalCacheData
                    )
                    actions = actionsResponse.actions.map(Self.mapAction)
                } catch let error as DomainError {
                    if case .unauthorized = error { throw error }
                    throw error
                }
            }
            let connections = Self.buildConnectionSummaries(
                connectors: connectorsDTO?.connectors ?? [],
                capabilities: capabilities,
                scope: context.profile.scope
            )
            let effectiveWebHandoffCapability: PersonalCapabilityState = capabilities.schemaVerified
                ? capabilities.webHandoff
                : .unverified
            let handoffStatus = await Self.resolveWebHandoffStatus(
                api: api,
                context: context,
                sessionId: webSessionId,
                capability: effectiveWebHandoffCapability
            )
            return PersonalOverviewPayload(
                capabilities: capabilities,
                connections: connections,
                pendingQueries: pendingQueries,
                actions: actions,
                webHandoffStatus: handoffStatus,
                deviceId: deviceId
            )
        }
    }

    public func updatePresence(
        online: Bool,
        supportedKinds: [PersonalQueryKind],
        ttlSecs: UInt64
    ) async throws -> PersonalDevicePresenceState {
        let clampedTTL = min(max(ttlSecs, 5), 300)
        return try await execute(requireStandard: true) { context in
            let response: DevicePresenceResponseDTO = try await api.put(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/device-presence",
                body: DevicePresenceRequestDTO(
                    online: online,
                    supportedKinds: supportedKinds.map(\.rawValue),
                    ttlSecs: clampedTTL
                ),
                bearerToken: context.token
            )
            return PersonalDevicePresenceState(
                deviceId: response.deviceId,
                online: response.online,
                supportedKinds: response.supportedKinds.compactMap(PersonalQueryKind.init(rawValue:))
            )
        }
    }

    public func fetchPendingQueries() async throws -> (deviceId: String, requests: [PersonalDevicePendingRequest]) {
        try await execute(requireStandard: true) { context in
            let response: PendingDeviceQueriesResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/device/pending",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return (
                deviceId: response.deviceId,
                requests: response.requests.compactMap(Self.mapPendingRequest)
            )
        }
    }

    public func respondToQuery(
        request: PersonalDevicePendingRequest,
        decision: PersonalDeviceDecision,
        payload: PersonalDeviceResponsePayload?
    ) async throws -> PersonalDeviceRespondOutcome {
        if request.isExpired() {
            throw DomainError.serverRefused(code: "request_expired", message: "요청 시간이 만료되어 응답을 폐기했습니다.")
        }
        return try await execute(requireStandard: true) { context in
            let response: DeviceRespondResponseDTO
            switch decision {
            case .denied:
                response = try await api.post(
                    baseURL: context.profile.baseURL,
                    path: "/api/personal-connections/device/respond",
                    body: DeviceRespondDeniedRequestDTO(
                        requestId: request.requestId,
                        deviceId: request.deviceId,
                        permissionVersion: request.permissionVersion,
                        decision: decision.rawValue
                    ),
                    bearerToken: context.token
                )
            case .accepted:
                switch payload {
                case .calendarBusy(let intervals):
                    guard case .calendarBusy(let scope) = request.scope else {
                        throw DomainError.invalidInput("일정 조회 범위와 응답 형식이 일치하지 않습니다.")
                    }
                    let clipped = Self.clipAndFormatBusyIntervals(intervals, scope: scope)
                    response = try await api.post(
                        baseURL: context.profile.baseURL,
                        path: "/api/personal-connections/device/respond",
                        body: DeviceRespondCalendarRequestDTO(
                            requestId: request.requestId,
                            deviceId: request.deviceId,
                            permissionVersion: request.permissionVersion,
                            decision: decision.rawValue,
                            payload: DeviceCalendarBusyPayloadDTO(busy: clipped)
                        ),
                        bearerToken: context.token
                    )
                case .contactSelected(let contact):
                    guard case .contactSelected(let scope) = request.scope else {
                        throw DomainError.invalidInput("연락처 조회 범위와 응답 형식이 일치하지 않습니다.")
                    }
                    let allowedSet = Set(scope.allowedFields)
                    var wireFields: [String: String] = [:]
                    for (field, value) in contact.fields where allowedSet.contains(field) {
                        if let clean = PersonalContactSanitizer.sanitizeSingleField(value) {
                            wireFields[field.rawValue] = clean
                        }
                    }
                    guard !wireFields.isEmpty else {
                        throw DomainError.invalidInput("허용된 연락처 필드가 비어 있습니다.")
                    }
                    response = try await api.post(
                        baseURL: context.profile.baseURL,
                        path: "/api/personal-connections/device/respond",
                        body: DeviceRespondContactRequestDTO(
                            requestId: request.requestId,
                            deviceId: request.deviceId,
                            permissionVersion: request.permissionVersion,
                            decision: decision.rawValue,
                            payload: DeviceContactPayloadDTO(contact: wireFields)
                        ),
                        bearerToken: context.token
                    )
                case nil:
                    throw DomainError.invalidInput("허용 응답에는 공유할 데이터가 필요합니다.")
                }
            }
            return PersonalDeviceRespondOutcome(
                recorded: response.recorded,
                requestId: response.requestId,
                status: response.status
            )
        }
    }

    public func fetchPersonalActions() async throws -> [PersonalActionRecord] {
        try await execute(requireStandard: true) { context in
            let response: PersonalActionsListResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return response.actions.map(Self.mapAction)
        }
    }

    public func fetchPersonalAction(actionId: String) async throws -> PersonalActionRecord {
        let encoded = try Self.encodeIdentifier(actionId, field: "actionId")
        return try await execute(requireStandard: true) { context in
            let response: PersonalActionSingleResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return Self.mapAction(response.action)
        }
    }

    public func fetchPersonalActionAudit(actionId: String) async throws -> [PersonalActionAuditEntry] {
        let encoded = try Self.encodeIdentifier(actionId, field: "actionId")
        return try await execute(requireStandard: true) { context in
            let response: PersonalActionAuditListResponseDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)/audit",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            return response.audit.map { item in
                PersonalActionAuditEntry(
                    auditId: item.auditId,
                    actionId: item.actionId,
                    effectId: item.effectId,
                    eventKind: item.eventKind,
                    actor: item.actor,
                    deviceId: item.deviceId,
                    recordedAtMs: item.recordedAt,
                    actionKind: item.actionKind,
                    connectionId: item.connectionId,
                    targetRef: item.targetRef,
                    outcome: item.outcome,
                    outcomeCode: item.outcomeCode,
                    externalRef: item.externalRef,
                    permissionVersion: item.permissionVersion
                )
            }
        }
    }

    public func approvePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionRecord {
        guard let approvalId = action.approvalId, !approvalId.isEmpty else {
            throw DomainError.invalidInput("승인 식별자가 없습니다.")
        }
        let encoded = try Self.encodeIdentifier(action.actionId, field: "actionId")
        return try await execute(requireStandard: true) { context in
            let response: PersonalActionApproveResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)/approve",
                body: PersonalBoundDecisionDTO(
                    approvalId: approvalId,
                    canonicalPayloadSha256: action.canonicalPayloadSha256,
                    permissionVersion: action.permissionVersion,
                    effectId: action.effectId
                ),
                bearerToken: context.token
            )
            return Self.mapAction(response.action)
        }
    }

    public func executePersonalAction(_ action: PersonalActionRecord) async throws -> PersonalActionExecutionOutcome {
        guard Wave3ParityPolicy.isValidActionId(action.actionId) else {
            throw DomainError.invalidInput("작업 식별자 형식이 올바르지 않습니다.")
        }
        guard let approvalId = action.approvalId, !approvalId.isEmpty else {
            throw DomainError.invalidInput("승인 식별자가 없습니다.")
        }
        guard action.approvedAtMs != nil else {
            throw DomainError.invalidInput("승인이 완료되지 않은 작업은 실행할 수 없습니다.")
        }
        guard action.rawState == PersonalActionState.pendingApproval.rawValue else {
            throw DomainError.invalidInput("실행 가능한 대기 상태가 아닙니다.")
        }
        guard !action.isExpired() else {
            throw DomainError.serverRefused(code: "request_expired", message: "실행 유효 시간이 만료되었습니다.")
        }
        let encoded = try Self.encodeIdentifier(action.actionId, field: "actionId")
        return try await execute(requireStandard: true) { context in
            let raw = try await api.postRawAllowingStatuses(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)/execute",
                body: PersonalBoundDecisionDTO(
                    approvalId: approvalId,
                    canonicalPayloadSha256: action.canonicalPayloadSha256,
                    permissionVersion: action.permissionVersion,
                    effectId: action.effectId
                ),
                bearerToken: context.token,
                acceptedErrorStatuses: [502]
            )
            let dto = try Self.decodeActionResultOrThrow(data: raw.data, statusCode: raw.statusCode)
            guard let ok = dto.ok, let reconcileRequired = dto.reconcileRequired else {
                throw DomainError.networkFailure("실행 결과 응답에 필수 확인 필드가 없습니다.")
            }
            guard dto.actionId == action.actionId, dto.effectId == action.effectId else {
                throw DomainError.invalidInput("실행 결과 식별자가 요청과 일치하지 않습니다.")
            }
            return PersonalActionExecutionOutcome(
                ok: ok,
                reconcileRequired: reconcileRequired,
                state: PersonalActionState(wire: dto.state),
                rawState: dto.state,
                actionId: dto.actionId,
                effectId: dto.effectId,
                externalRef: dto.externalRef,
                externalLink: dto.externalLink,
                confirmedStart: dto.confirmedStart,
                confirmedEnd: dto.confirmedEnd,
                outcomeCode: dto.outcomeCode,
                action: Self.mapAction(dto.action),
                httpStatus: raw.statusCode
            )
        }
    }

    public func reconcilePersonalAction(
        actionId: String,
        providerResultId: String? = nil
    ) async throws -> PersonalActionReconciliationOutcome {
        guard Wave3ParityPolicy.isValidActionId(actionId) else {
            throw DomainError.invalidInput("작업 식별자 형식이 올바르지 않습니다.")
        }
        let cleanedProviderId: String?
        if let rawId = providerResultId?.trimmingCharacters(in: .whitespacesAndNewlines), !rawId.isEmpty {
            guard Wave3ParityPolicy.isValidProviderResultId(rawId) else {
                throw DomainError.invalidInput("외부 결과 식별자 형식이 올바르지 않습니다.")
            }
            cleanedProviderId = rawId
        } else {
            cleanedProviderId = nil
        }
        let encoded = try Self.encodeIdentifier(actionId, field: "actionId")
        return try await execute(requireStandard: true) { context in
            let raw = try await api.postRawAllowingStatuses(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)/reconcile",
                body: PersonalReconcileRequestDTO(providerResultId: cleanedProviderId),
                bearerToken: context.token,
                acceptedErrorStatuses: [503]
            )
            let dto = try Self.decodeActionResultOrThrow(data: raw.data, statusCode: raw.statusCode)
            guard let reconciled = dto.reconciled else {
                throw DomainError.networkFailure("결과 확인 응답에 reconciled 필드가 없습니다.")
            }
            guard dto.actionId == actionId else {
                throw DomainError.invalidInput("결과 확인 식별자가 요청과 일치하지 않습니다.")
            }
            return PersonalActionReconciliationOutcome(
                reconciled: reconciled,
                state: PersonalActionState(wire: dto.state),
                rawState: dto.state,
                actionId: dto.actionId,
                effectId: dto.effectId,
                externalRef: dto.externalRef,
                externalLink: dto.externalLink,
                confirmedStart: dto.confirmedStart,
                confirmedEnd: dto.confirmedEnd,
                outcomeCode: dto.outcomeCode,
                action: Self.mapAction(dto.action),
                httpStatus: raw.statusCode
            )
        }
    }

    private static func decodeActionResultOrThrow(data: Data, statusCode: Int) throws -> PersonalActionResultDTO {
        if let dto = try? JSONDecoder().decode(PersonalActionResultDTO.self, from: data) {
            return dto
        }
        if let envelope = try? JSONDecoder().decode(ApiErrorEnvelope.self, from: data),
           let detail = envelope.error {
            throw DomainError.serverRefused(
                code: detail.code ?? "http_\(statusCode)",
                message: detail.message ?? "Server returned status \(statusCode)"
            )
        }
        throw DomainError.networkFailure("HTTP \(statusCode)")
    }

    public func rejectPersonalAction(actionId: String, reason: String?) async throws -> PersonalActionRecord {
        let encoded = try Self.encodeIdentifier(actionId, field: "actionId")
        let cleaned = reason?.trimmingCharacters(in: .whitespacesAndNewlines)
        return try await execute(requireStandard: true) { context in
            let response: PersonalActionRejectResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/actions/\(encoded)/reject",
                body: PersonalActionRejectRequestDTO(
                    reason: (cleaned?.isEmpty == false) ? cleaned : nil
                ),
                bearerToken: context.token
            )
            return Self.mapAction(response.action)
        }
    }

    public func fetchWebHandoffStatus(
        sessionId: String?,
        capability: PersonalCapabilityState
    ) async throws -> PersonalWebHandoffStatus {
        try await execute(requireStandard: false) { context in
            await Self.resolveWebHandoffStatus(
                api: api,
                context: context,
                sessionId: sessionId,
                capability: capability
            )
        }
    }

    private func execute<T: Sendable>(
        requireStandard: Bool,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context = try await profileStore.activeRequestContext()
        if let boundHost {
            guard context.profile.id == boundHost.id,
                  context.profile.baseURL == boundHost.baseURL,
                  context.profile.environmentId == boundHost.environmentId,
                  context.profile.scope == boundHost.scope else {
                throw DomainError.noActiveProfile
            }
        }
        if requireStandard && context.profile.scope != .standard {
            throw DomainError.serverRefused(
                code: "readonly_device_forbidden",
                message: "보기 전용 또는 권한 미확인 기기에서는 자료 공유와 외부 작업 승인을 할 수 없습니다."
            )
        }
        return try await profileStore.executeIsolated(context: context, operation: operation)
    }

    private static func resolveWebHandoffStatus(
        api: AgentFlowAPIClient,
        context: HostRequestContext,
        sessionId: String?,
        capability: PersonalCapabilityState
    ) async -> PersonalWebHandoffStatus {
        guard capability == .available,
              let sessionId,
              !sessionId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              let encoded = try? encodeIdentifier(sessionId, field: "sessionId") else {
            return .ownerHostGuidance(capability: capability, webSessionId: sessionId)
        }
        do {
            let dto: WebHandoffSessionStatusDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/personal-connections/handoff/sessions/\(encoded)",
                bearerToken: context.token,
                cachePolicy: .reloadIgnoringLocalCacheData
            )
            let state: PersonalWebHandoffSessionState
            let guidance: String
            switch dto.status {
            case "active":
                state = .active
                guidance = "서버가 웹 로그인 세션을 확인했습니다."
            case "expired":
                state = .expired
                guidance = "웹 로그인 세션이 만료되었습니다. 소유자 데스크톱 화면에서 다시 로그인하세요."
            case "revoked":
                state = .revoked
                guidance = "웹 로그인 세션이 철회되었습니다. 소유자 데스크톱 화면에서 새로 인계하세요."
            case "handoff_pending":
                state = .pending
                guidance = "웹 로그인 인계가 대기 중입니다. 소유자 데스크톱 화면에서 계속 진행하세요."
            case "owner_exclusive_control":
                state = .ownerExclusiveControl
                guidance = "소유자 데스크톱 화면에서 직접 로그인을 진행 중입니다."
            default:
                state = .ownerHostRequired
                guidance = "소유자 데스크톱 화면에서 웹 로그인 상태를 확인하세요."
            }
            return PersonalWebHandoffStatus(
                state: state,
                webSessionId: dto.webSessionId,
                siteId: dto.siteId,
                origin: dto.origin,
                accountId: dto.accountId,
                persistenceMode: dto.persistenceMode,
                observedAt: dto.observedAt,
                guidanceKo: guidance
            )
        } catch {
            return .ownerHostGuidance(capability: capability, webSessionId: sessionId)
        }
    }

    private static func mapCapabilities(_ dto: PersonalSnapshotCapabilitiesDTO.CapabilitiesDTO?) -> PersonalCapabilitiesSnapshot {
        guard let dto, dto.schema == 1 else {
            return .unverified
        }
        let items = dto.items ?? [:]
        func resolve(_ key: String) -> PersonalCapabilityState {
            guard let item = items[key] else { return .unavailable }
            return item.state == "available" ? .available : .unavailable
        }
        return PersonalCapabilitiesSnapshot(
            schemaVerified: true,
            connectorRead: resolve("personal_assist.connector_read"),
            webRead: resolve("personal_assist.web_read"),
            webHandoff: resolve("personal_assist.web_handoff"),
            deviceQuery: resolve("personal_assist.device_query"),
            assistAction: resolve("personal_assist.action")
        )
    }

    private static func buildConnectionSummaries(
        connectors: [ExternalConnectorStatusDTO],
        capabilities: PersonalCapabilitiesSnapshot,
        scope: MobileScope
    ) -> [PersonalConnectionAccessSummary] {
        let isStandard = scope == .standard
        return connectors.map { dto in
            let healthy = dto.state.lowercased() == "connected" || dto.state.lowercased() == "healthy" || dto.state.lowercased() == "ok"
            let readLabel: String
            if !capabilities.schemaVerified {
                readLabel = "권한 미확인"
            } else if capabilities.connectorRead == .available && healthy {
                readLabel = "조회 허용"
            } else {
                readLabel = "조회 비활성"
            }
            let approvalLabel: String
            if !isStandard {
                approvalLabel = "보기 전용 (차단)"
            } else if !capabilities.schemaVerified {
                approvalLabel = "권한 미확인 (차단)"
            } else if capabilities.assistAction == .available && healthy {
                approvalLabel = "승인 가능"
            } else {
                approvalLabel = "승인 비활성"
            }
            return PersonalConnectionAccessSummary(
                id: dto.id,
                label: dto.label,
                serviceKind: dto.kind,
                readStatusLabelKo: readLabel,
                approvalStatusLabelKo: approvalLabel,
                isHealthy: healthy
            )
        }
    }

    private static func mapPendingRequest(_ dto: PendingDeviceQueriesResponseDTO.ItemDTO) -> PersonalDevicePendingRequest? {
        guard let kind = PersonalQueryKind(rawValue: dto.queryKind) else { return nil }
        let scope: PersonalDeviceQueryScope
        switch kind {
        case .calendarBusy:
            guard case .object(let dict) = dto.scope,
                  case .string(let tz) = dict["timeZone"],
                  case .string(let startISO) = dict["start"],
                  case .string(let endISO) = dict["end"],
                  let startDate = parseISO8601Date(startISO),
                  let endDate = parseISO8601Date(endISO),
                  startDate < endDate else {
                return nil
            }
            scope = .calendarBusy(PersonalCalendarBusyScope(
                timeZone: tz,
                startISO: startISO,
                endISO: endISO,
                startDate: startDate,
                endDate: endDate
            ))
        case .contactSelected:
            guard case .object(let dict) = dto.scope,
                  case .array(let rawFields) = dict["allowedFields"] else {
                return nil
            }
            let fields: [PersonalContactField] = rawFields.compactMap { item in
                guard case .string(let raw) = item else { return nil }
                return PersonalContactField(rawValue: raw)
            }
            guard !fields.isEmpty else { return nil }
            scope = .contactSelected(PersonalContactSelectedScope(allowedFields: fields))
        }
        return PersonalDevicePendingRequest(
            requestId: dto.requestId,
            deviceId: dto.deviceId,
            botId: dto.botId,
            conversationId: dto.conversationId,
            queryKind: kind,
            scope: scope,
            expiresAtISO: dto.expiresAt,
            expiresAt: parseISO8601Date(dto.expiresAt),
            permissionVersion: dto.permissionVersion
        )
    }

    private static func mapAction(_ dto: PersonalActionSummaryDTO) -> PersonalActionRecord {
        PersonalActionRecord(
            actionId: dto.actionId,
            approvalId: dto.approvalId,
            owner: dto.owner,
            deviceScope: dto.deviceScope,
            botId: dto.botId,
            conversationId: dto.conversationId,
            connectionId: dto.connectionId,
            connectorId: dto.connectorId,
            serviceKind: dto.serviceKind,
            accountId: dto.accountId,
            actionKind: PersonalActionKind(rawValue: dto.actionKind),
            rawActionKind: dto.actionKind,
            state: PersonalActionState(wire: dto.state),
            rawState: dto.state,
            canonicalPayloadSha256: dto.canonicalPayloadSha256,
            effectFingerprint: dto.effectFingerprint,
            effectId: dto.effectId,
            permissionVersion: dto.permissionVersion,
            policyEpoch: dto.policyEpoch,
            expiresAtMs: dto.expiresAt,
            confirmRepeat: dto.confirmRepeat,
            targetRef: dto.targetRef,
            previewSummaryLines: formatPreviewLines(dto.preview),
            approvedAtMs: dto.approvedAt,
            approvedBy: dto.approvedBy,
            approvedDevice: dto.approvedDevice,
            claimedAtMs: dto.claimedAt,
            dispatchAttemptedAtMs: dto.dispatchAttemptedAt,
            completedAtMs: dto.completedAt,
            outcomeCode: dto.outcomeCode,
            externalRef: dto.externalRef,
            externalLink: dto.externalLink,
            confirmedStart: dto.confirmedStart,
            confirmedEnd: dto.confirmedEnd,
            createdAtMs: dto.createdAt,
            updatedAtMs: dto.updatedAt
        )
    }

    package static func decodeActionRecord(from data: Data) throws -> PersonalActionRecord {
        let dto = try JSONDecoder().decode(PersonalActionSummaryDTO.self, from: data)
        return mapAction(dto)
    }

    package static func mergeBusyIntervals(_ intervals: [PersonalBusyInterval]) -> [PersonalBusyInterval] {
        let sorted = intervals.sorted()
        var merged: [PersonalBusyInterval] = []
        for interval in sorted {
            if let last = merged.last, interval.start <= last.end {
                let combinedEnd = max(last.end, interval.end)
                if let combined = PersonalBusyInterval(start: last.start, end: combinedEnd) {
                    merged[merged.count - 1] = combined
                }
            } else {
                merged.append(interval)
            }
        }
        return merged
    }

    private static func formatPreviewLines(_ preview: PersonalJSONValue?) -> [String] {
        guard case .object(let dict) = preview else { return [] }
        let orderedKeys = [
            "to", "cc", "subject", "body", "replyToMessageId", "threadId",
            "channelId", "threadTs", "text",
            "calendarId", "title", "start", "end", "timeZone", "allDay",
            "attendees", "sendInvites", "description", "reminderMinutes", "allowConflicts"
        ]
        var seen = Set<String>()
        var lines: [String] = []
        for key in orderedKeys {
            guard let value = dict[key] else { continue }
            seen.insert(key)
            if let formatted = formatPreviewValue(value) {
                lines.append("\(key): \(formatted)")
            }
        }
        for key in dict.keys.sorted() where !seen.contains(key) {
            guard let value = dict[key] else { continue }
            if let formatted = formatPreviewValue(value) {
                lines.append("\(key): \(formatted)")
            }
        }
        return lines
    }

    private static func formatPreviewValue(_ value: PersonalJSONValue) -> String? {
        switch value {
        case .string(let s):
            let trimmed = s.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        case .array(let arr):
            let parts = arr.compactMap { item -> String? in
                if case .string(let s) = item { return s }
                return nil
            }
            return parts.isEmpty ? nil : parts.joined(separator: ", ")
        case .int(let n):
            return String(n)
        case .double(let d):
            return String(d)
        case .bool(let b):
            return b ? "예" : "아니오"
        case .object, .null:
            return nil
        }
    }

    private static func clipAndFormatBusyIntervals(
        _ intervals: [PersonalBusyInterval],
        scope: PersonalCalendarBusyScope
    ) -> [DeviceBusyIntervalDTO] {
        let formatter = ISO8601DateFormatter()
        formatter.timeZone = TimeZone(secondsFromGMT: 0)
        formatter.formatOptions = [.withInternetDateTime]
        let clipped: [PersonalBusyInterval] = intervals.compactMap { item in
            guard item.end > scope.startDate && item.start < scope.endDate else { return nil }
            let start = max(item.start, scope.startDate)
            let end = min(item.end, scope.endDate)
            return PersonalBusyInterval(start: start, end: end)
        }
        let merged = mergeBusyIntervals(clipped).prefix(256)
        return merged.map { interval in
            DeviceBusyIntervalDTO(
                start: formatter.string(from: interval.start),
                end: formatter.string(from: interval.end)
            )
        }
    }

    private static func parseISO8601Date(_ raw: String) -> Date? {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let parsed = fractional.date(from: raw) {
            return parsed
        }
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]
        return standard.date(from: raw)
    }

    private static func encodeIdentifier(_ raw: String, field: String) throws -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty,
              let encoded = RemoteHostProfile.encodePathSegment(trimmed) else {
            throw DomainError.invalidInput("\(field) 형식이 올바르지 않습니다.")
        }
        return encoded
    }
}

extension WorkspaceClient {
    package func personalDeviceClient() -> LivePersonalDeviceClient {
        LivePersonalDeviceClient(api: api, profileStore: profiles, boundHost: host)
    }
}
