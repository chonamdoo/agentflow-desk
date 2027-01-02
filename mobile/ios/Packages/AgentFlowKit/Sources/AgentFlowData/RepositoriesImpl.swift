import AgentFlowAGUI
import AgentFlowDomain
import Factory
import Foundation

public actor RemoteProfileStore: ConnectionRepository {
    private let defaultsKey = "agentflow.remote.profiles.v1"
    let roomOutbox: RoomOutbox
    private let activeKey = "agentflow.remote.activeProfileId.v1"
    private let tokenStore: any SecureTokenStore
    private let apiClient: AgentFlowAPIClient
    private let vpnMonitor: TailscaleNetworkMonitor
    private var profiles: [RemoteHostProfile]
    private var activeId: String?
    private var pairedGeneration: UInt64 = 0
    private var instanceId: String = UUID().uuidString

    func currentGuardSnapshot() -> (pairedGeneration: UInt64, instanceId: String) {
        (pairedGeneration: pairedGeneration, instanceId: instanceId)
    }

    private func rotateRequestGuard() {
        pairedGeneration &+= 1
        instanceId = UUID().uuidString
    }

    public init(
        tokenStore: any SecureTokenStore = KeychainTokenStore(),
        apiClient: AgentFlowAPIClient = AgentFlowAPIClient(),
        vpnMonitor: TailscaleNetworkMonitor = TailscaleNetworkMonitor()
    ) {
        self.tokenStore = tokenStore
        self.apiClient = apiClient
        self.vpnMonitor = vpnMonitor
        self.roomOutbox = RoomOutbox()
        if let data = UserDefaults.standard.data(forKey: defaultsKey),
           let decoded = try? JSONDecoder().decode([RemoteHostProfile].self, from: data) {
            self.profiles = decoded
        } else {
            self.profiles = []
        }
        self.activeId = UserDefaults.standard.string(forKey: activeKey)
    }

    init(
        tokenStore: any SecureTokenStore,
        apiClient: AgentFlowAPIClient,
        vpnMonitor: TailscaleNetworkMonitor = TailscaleNetworkMonitor(),
        roomOutbox: RoomOutbox
    ) {
        self.tokenStore = tokenStore
        self.apiClient = apiClient
        self.vpnMonitor = vpnMonitor
        self.roomOutbox = roomOutbox
        if let data = UserDefaults.standard.data(forKey: defaultsKey),
           let decoded = try? JSONDecoder().decode([RemoteHostProfile].self, from: data) {
            self.profiles = decoded
        } else {
            self.profiles = []
        }
        self.activeId = UserDefaults.standard.string(forKey: activeKey)
    }

    public func loadProfiles() async -> [RemoteHostProfile] {
        profiles
    }

    public func activeProfile() async -> RemoteHostProfile? {
        if let activeId, let match = profiles.first(where: { $0.id == activeId }) {
            return match
        }
        return profiles.first
    }

    func roomCredentials() throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = profiles.first(where: { $0.id == activeId }) ?? profiles.first else {
            throw DomainError.noActiveProfile
        }
        return (profile, bearerToken(for: profile.id))
    }

    public func bearerToken(for profileId: String) -> String? {
        tokenStore.loadToken(forKey: "token.\(profileId)")
    }

    public func bearerTokenResult(for profileId: String) -> KeychainLoadResult {
        tokenStore.loadTokenResult(forKey: "token.\(profileId)")
    }

    public func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws {
        let oldProfile = profiles.first(where: { $0.id == profile.id })
        let oldToken = self.bearerToken(for: profile.id)
        if let bearerToken, !bearerToken.isEmpty {
            try tokenStore.saveToken(bearerToken, forKey: "token.\(profile.id)")
        }
        if let idx = profiles.firstIndex(where: { $0.id == profile.id }) {
            profiles[idx] = profile
        } else {
            profiles.insert(profile, at: 0)
        }
        if activeId == nil {
            activeId = profile.id
        }
        persist()
        let tokenChanged = bearerToken.map { !$0.isEmpty && $0 != oldToken } ?? false
        let routeChanged = oldProfile.map { $0.baseURL != profile.baseURL } ?? false
        let scopeChanged = oldProfile.map { $0.scope != profile.scope } ?? false
        let envChanged = oldProfile.map { $0.environmentId != profile.environmentId } ?? false
        if activeId == profile.id && (oldProfile == nil || tokenChanged || routeChanged || scopeChanged || envChanged || profile.scope != .standard) {
            rotateRequestGuard()
            apiClient.connectionIdStore.clearAll()
        }
        if let oldProfile, let oldToken, (tokenChanged || routeChanged) {
            try? await roomOutbox.clear(owner: RoomDeliveryKey.owner(profile: oldProfile, token: oldToken))
        }
    }

    public func selectProfile(id: String) async throws -> RemoteHostProfile {
        guard let profile = profiles.first(where: { $0.id == id }) else {
            throw DomainError.noActiveProfile
        }
        if activeId != profile.id || profile.scope != .standard {
            rotateRequestGuard()
            apiClient.connectionIdStore.clearAll()
        }
        activeId = profile.id
        persist()
        return profile
    }

    public func deleteProfile(id: String) async throws {
        let previous = profiles.first { $0.id == id }
        let token = bearerToken(for: id)
        let wasActive = activeId == id
        profiles.removeAll { $0.id == id }
        tokenStore.deleteToken(forKey: "token.\(id)")
        if wasActive {
            activeId = profiles.first?.id
            rotateRequestGuard()
            apiClient.connectionIdStore.clearAll()
        }
        persist()
        if let previous, let token {
            try? await roomOutbox.clear(owner: RoomDeliveryKey.owner(profile: previous, token: token))
        }
    }

    public func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth {
        let rawToken = bearerToken(for: profile.id)
        let isSecureTransport = profile.transport == .loopback || profile.baseURL.scheme?.lowercased() == "https"
        let token = isSecureTransport ? rawToken : nil
        return try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/health",
            bearerToken: token
        )
    }

    public func exchangePairing(
        payload: PairingPayload,
        environmentId: String,
        deviceLabel: String,
        biometricPublicKey: String?
    ) async throws -> (profile: RemoteHostProfile, bearerToken: String) {
        guard let code = payload.pairingCode else {
            throw DomainError.invalidInput("Pairing code is missing.")
        }
        let env = environmentId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !env.isEmpty else {
            throw DomainError.invalidInput("Host environment id is missing.")
        }
        let body = PairExchangeRequestDTO(
            code: code,
            deviceLabel: deviceLabel,
            env: env,
            biometricPublicKey: biometricPublicKey
        )
        let response: PairExchangeResponseDTO = try await apiClient.post(
            baseURL: payload.primaryURL,
            path: "/api/auth/pair/exchange",
            body: body
        )
        let resolvedScope = MobileScope(rawValue: response.scope) ?? payload.scope
        let canonicalId = RemoteHostProfile.canonicalProfileId(for: payload.primaryURL)
        let label = response.boundHost.isEmpty
            ? (payload.primaryURL.host ?? "Nara")
            : response.boundHost
        let profile = RemoteHostProfile(
            id: canonicalId,
            label: label,
            baseURL: payload.primaryURL,
            tailscaleHost: payload.tailscaleHost ?? response.boundHost,
            lanHost: payload.lanHost,
            environmentId: response.hostId,
            scope: resolvedScope,
            agUiStreamTemplate: payload.agUiStreamTemplate,
            lastVerifiedVersion: response.serverVersion,
            lastCheckedAt: Date()
        )
        return (profile, response.sessionToken)
    }

    public func currentVpnStatus() async -> VpnInterfaceStatus {
        await vpnMonitor.currentStatus()
    }

    public func fetchHostEnvironment(baseURL: URL) async throws -> HostEnvironment {
        let dto: HostEnvironmentDTO = try await apiClient.get(
            baseURL: baseURL,
            path: "/.well-known/afdesk/environment"
        )
        return HostEnvironment(environmentId: dto.environmentId, serverVersion: dto.serverVersion, afVersion: dto.afVersion)
    }

    private func persist() {
        if let encoded = try? JSONEncoder().encode(profiles) {
            UserDefaults.standard.set(encoded, forKey: defaultsKey)
        }
        UserDefaults.standard.set(activeId, forKey: activeKey)
    }
}

/// `{}` body for routes that take no fields.
public struct EmptyBody: Encodable, Sendable {
    public init() {}
}

private protocol SessionUsageResponse: Decodable, Sendable {
    var sessionId: String { get }
}

public final class LiveAgentFlowRepository: ComposerModelRepository, ComposerUsageRepository, SessionCompactionPolicyRepository, BotRepository, InboxRepository, ProjectRepository, EstopRepository, Sendable {
    let apiClient: AgentFlowAPIClient
    let profileStore: RemoteProfileStore
    private let signer: any BiometricSigner
    private let assetGate: BoundedConcurrencyGate
    private let genUiAuthority: GenUiSubmissionAuthority
    private let realtimeClient: LiveDeskRoomRealtimeClient?

    public init(
        apiClient: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        signer: any BiometricSigner,
        assetGate: BoundedConcurrencyGate = BoundedConcurrencyGate(),
        genUiAuthority: GenUiSubmissionAuthority = GenUiSubmissionAuthority(),
        realtimeClient: LiveDeskRoomRealtimeClient? = nil
    ) {
        self.genUiAuthority = genUiAuthority
        self.apiClient = apiClient
        self.profileStore = profileStore
        self.signer = signer
        self.assetGate = assetGate
        self.realtimeClient = realtimeClient
    }

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        let token = await profileStore.bearerToken(for: profile.id)
        return (profile, token)
    }

    private func encodedSegment(_ value: String, field: String) throws -> String {
        guard let encoded = RemoteHostProfile.encodePathSegment(value) else {
            throw DomainError.invalidInput("Invalid \(field).")
        }
        return encoded
    }

    public func fetchBots() async throws -> [BotSummary] {
        let (profile, token) = try await activeContext()
        let dto: BotsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots",
            bearerToken: token
        )
        return dto.bots
            .filter { ($0.state ?? "").lowercased() != "archived" }
            .map { DtoMapper.mapBot($0) }
    }

    public func fetchRooms() async throws -> [RoomSummary] {
        let (profile, token) = try await activeContext()
        let dto: RoomsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms",
            bearerToken: token
        )
        return dto.rooms.map(SurfaceMapper.room)
    }

    public func fetchRoomDetail(roomId: String) async throws -> RoomSummary {
        try await loadRoom(roomId: roomId).room
    }

    public func loadRoom(
        roomId: String, isCompletionRefresh: Bool = false
    ) async throws -> (room: RoomSummary, delivery: RoomDeliveryContext?) {
        let (profile, token) = try await profileStore.roomCredentials()
        let encodedRoom = try encodedSegment(roomId, field: "roomId")
        let dto: RoomEnvelopeDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)",
            bearerToken: token
        )
        guard dto.room.roomId == roomId else { throw DomainError.invalidInput("다른 방의 응답이에요.") }
        var room = SurfaceMapper.room(dto.room)
        if let detail = dto.room.replyProgress, detail.matches(room.activeChainId),
           let chain = try? encodedSegment(detail.chainId, field: "chainId") {
            let pinned: RoomReplyEnvelope?
            do {
                pinned = try await apiClient.get(
                    baseURL: profile.baseURL,
                    path: "/api/bots/rooms/\(encodedRoom)/chains/\(chain)/reply-progress",
                    bearerToken: token
                )
            } catch DomainError.unauthorized {
                throw DomainError.unauthorized
            } catch is CancellationError {
                throw CancellationError()
            } catch let error as DomainError {
                if isCompletionRefresh, case .transportFailure = error { throw error }
                pinned = nil
            } catch {
                pinned = nil
            }
            if pinned?.chainId == detail.chainId, let evidence = pinned?.replyProgress,
               evidence.matches(detail.chainId) {
                room.replyProgress = evidence
            }
        }
        try Task.checkCancellation()
        let current = try await profileStore.roomCredentials()
        guard current.profile == profile, current.token == token else { throw DomainError.noActiveProfile }
        let delivery = try dto.room.roomSendScope.map {
            try RoomDeliveryKey(profile: profile, token: token, roomId: roomId, scope: $0).context
        }
        return (room, delivery)
    }

    private func deliveryKey(_ context: RoomDeliveryContext) async throws -> RoomDeliveryKey {
        let (profile, token) = try await profileStore.roomCredentials()
        let key = try RoomDeliveryKey(profile: profile, token: token, roomId: context.roomId, scope: context.scope)
        guard key.context == context else { throw DomainError.noActiveProfile }
        return key
    }

    public func isCurrentDelivery(_ context: RoomDeliveryContext) async -> Bool {
        (try? await deliveryKey(context)) != nil
    }

    public func checkHeldExecution(_ context: RoomDeliveryContext, id: String, resumeToken: String?) async throws -> HeldExecutionState {
        struct Reply: Decodable, Sendable {
            let status: String
            let resumeToken: String?
        }
        let (profile, token) = try await profileStore.roomCredentials()
        let key = try RoomDeliveryKey(profile: profile, token: token, roomId: context.roomId, scope: context.scope)
        guard key.context == context, profile.scope != .readonly else { throw DomainError.unauthorized }
        let encodedRoom = try encodedSegment(context.roomId, field: "roomId")
        let action = resumeToken == nil ? "delivery-status" : "resume-delivery"
        var body = ["roomSendScope": context.scope, "clientMessageId": id]
        body["resumeToken"] = resumeToken
        let reply: Reply = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)/\(action)",
            body: body,
            bearerToken: token
        )
        guard await isCurrentDelivery(context) else { throw DomainError.noActiveProfile }
        switch reply.status {
        case "accepted": return .accepted
        case "reserved": return .waiting
        case "resumable" where resumeToken == nil:
            guard let value = reply.resumeToken, !value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return .unknown }
            return .resumable(value)
        default: return .unknown
        }
    }

    public func pendingRoomMessage(_ context: RoomDeliveryContext) async throws -> PendingRoomDelivery? {
        let key = try await deliveryKey(context)
        let pending = try await profileStore.roomOutbox.pending(key)
        guard await isCurrentDelivery(context) else { throw DomainError.noActiveProfile }
        return pending
    }

    public func discardRoomMessage(_ context: RoomDeliveryContext, record: PendingRoomDelivery) async throws {
        let key = try await deliveryKey(context)
        try await profileStore.roomOutbox.discard(key, record: record)
    }

    public func fetchRoomMessagesPage(
        roomId: String,
        beforeSeq: String?,
        limit: Int
    ) async throws -> RoomMessagesPage? {
        let (profile, token) = try await activeContext()
        let encodedRoom = try encodedSegment(roomId, field: "roomId")
        let clampedLimit = BoundedPaging.clampLimit(limit)
        var queryItems = [URLQueryItem(name: "limit", value: String(clampedLimit))]
        if let cleanBefore = beforeSeq?.trimmingCharacters(in: .whitespacesAndNewlines), !cleanBefore.isEmpty {
            queryItems.append(URLQueryItem(name: "beforeSeq", value: cleanBefore))
        }
        let dto: RoomMessagesPageDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)/messages",
            queryItems: queryItems,
            bearerToken: token
        )
        return SurfaceMapper.roomMessagesPage(dto, fallbackRoomId: roomId)
    }

    public func createRoom(
        name: String,
        mode: String,
        botIds: [String],
        maxHops: Int?,
        coordinatorBotId: String?,
        starterPrompt: String?
    ) async throws -> RoomSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 만들 수 없습니다.")
        }
        let dto: RoomEnvelopeDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms",
            body: CreateRoomRequestDTO(
                name: name,
                mode: mode,
                botIds: botIds,
                maxHops: maxHops,
                coordinatorBotId: coordinatorBotId,
                starterPrompt: starterPrompt
            ),
            bearerToken: token
        )
        return SurfaceMapper.room(dto.room)
    }

    public func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?
    ) async throws -> RoomSummary {
        try await updateRoom(
            roomId: roomId,
            name: name,
            botIds: botIds,
            mode: mode,
            maxHops: maxHops,
            coordinatorBotId: coordinatorBotId,
            turnSeq: nil
        )
    }

    public func updateRoom(
        roomId: String,
        name: String?,
        botIds: [String]?,
        mode: String?,
        maxHops: Int?,
        coordinatorBotId: String?,
        turnSeq: Int?
    ) async throws -> RoomSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 수정할 수 없습니다.")
        }
        let encodedRoom = try encodedSegment(roomId, field: "roomId")
        let dto: RoomEnvelopeDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)",
            body: PatchRoomRequestDTO(
                name: name,
                botIds: botIds,
                mode: mode,
                maxHops: maxHops,
                coordinatorBotId: coordinatorBotId,
                turnSeq: turnSeq
            ),
            bearerToken: token
        )
        return SurfaceMapper.room(dto.room)
    }

    public func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft]
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: nil,
            resume: false
        )
    }

    public func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume,
            deepDrill: nil
        )
    }

    public func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume,
            deepDrill: deepDrill,
            replyTarget: nil
        )
    }

    public func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?
    ) async throws -> RoomSummary {
        try await sendRoomMessage(
            roomId: roomId,
            content: content,
            turnSeq: turnSeq,
            targetBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode,
            resume: resume,
            deepDrill: deepDrill,
            replyTarget: replyTarget,
            materialRef: nil
        )
    }

    public func sendRoomMessage(
        roomId: String,
        content: String,
        turnSeq: Int?,
        targetBotId: String?,
        attachments: [ChatAttachmentDraft],
        sendMode: RoomSendMode?,
        resume: Bool,
        deepDrill: Bool?,
        replyTarget: RoomReplyTarget?,
        materialRef: MaterialRef?
    ) async throws -> RoomSummary {
        guard let context = try await loadRoom(roomId: roomId).delivery else {
            throw DomainError.invalidInput("그룹 전송 내역을 확인할 수 없어요. 서버 버전을 확인해 주세요.")
        }
        let request = SendRoomMessageRequestDTO(
            content: content,
            roomSendScope: context.scope,
            turnSeq: turnSeq,
            toBotId: targetBotId,
            attachments: attachments,
            sendMode: sendMode?.rawValue,
            resume: resume ? true : nil,
            deepDrill: deepDrill,
            replyTarget: replyTarget,
            materialRef: materialRef
        )
        return try await deliverRoomMessage(context, request: request)
    }

    private func reconcileRoomDelivery(
        _ context: RoomDeliveryContext,
        requestId: String
    ) async throws -> RoomDeliveryReconciliation {
        let (profile, token) = try await profileStore.roomCredentials()
        guard let active = try? RoomDeliveryKey(profile: profile, token: token, roomId: context.roomId, scope: context.scope),
              active.context == context else {
            throw DomainError.noActiveProfile
        }
        let encodedRoom = try encodedSegment(context.roomId, field: "roomId")
        let dto: RoomEnvelopeDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)",
            bearerToken: token
        )
        guard dto.room.roomId == context.roomId else {
            throw DomainError.invalidInput("다른 방의 응답이에요.")
        }
        let current = try await profileStore.roomCredentials()
        guard current.profile == profile, current.token == token else {
            throw DomainError.noActiveProfile
        }
        if let serverScope = dto.room.roomSendScope, serverScope != context.scope {
            throw DomainError.serverRefused(
                code: "room_sender_changed",
                message: "발신 세션이 바뀌었어요. 대화방을 새로고침해 주세요."
            )
        }
        let summary = SurfaceMapper.room(dto.room)
        let heldStates: Set<String> = ["unknown", "reserved"]
        let confirmedStates: Set<String> = ["accepted", "executed", "confirmed", "completed"]
        let deliveryEntries: [RoomDeliveryStateDTO] =
            (dto.room.activeQueueLaunch.map { [$0] } ?? []) + (dto.room.pendingDeliveries ?? [])
        for entry in deliveryEntries {
            if entry.clientMessageId == requestId || entry.requestId == requestId {
                let rawState = (entry.state ?? entry.status ?? "").lowercased()
                if heldStates.contains(rawState) {
                    return .heldOnServer(state: rawState, room: summary)
                }
                if confirmedStates.contains(rawState) {
                    return .confirmedOnServer(summary)
                }
            }
        }
        for queued in dto.room.queuedMessages ?? [] {
            if queued.clientMessageId == requestId || queued.requestId == requestId {
                let rawState = (queued.state ?? queued.status ?? "").lowercased()
                if heldStates.contains(rawState) {
                    return .heldOnServer(state: rawState, room: summary)
                }
                return .confirmedOnServer(summary)
            }
        }
        for message in dto.room.messages ?? [] {
            if message.clientMessageId == requestId || message.requestId == requestId {
                return .confirmedOnServer(summary)
            }
        }
        return .notObserved
    }

    public func deliverRoomMessage(
        _ context: RoomDeliveryContext,
        request: SendRoomMessageRequestDTO? = nil,
        retry: PendingRoomDelivery? = nil
    ) async throws -> RoomSummary {
        let key = try await deliveryKey(context)
        let encodedRoom = try encodedSegment(context.roomId, field: "roomId")
        guard request?.roomSendScope == context.scope || (request == nil && retry != nil) else {
            throw DomainError.invalidInput("이 대화방에서 보낼 수 없는 요청이에요.")
        }
        let reconcileHandler: (@Sendable (String) async throws -> RoomDeliveryReconciliation)?
        if retry == nil {
            reconcileHandler = nil
        } else {
            reconcileHandler = { @Sendable [self] requestId in
                try await self.reconcileRoomDelivery(context, requestId: requestId)
            }
        }
        return try await profileStore.roomOutbox.deliver(
            key,
            request: request,
            retry: retry,
            reconcile: reconcileHandler
        ) { [self] body in
            let (profile, token) = try await profileStore.roomCredentials()
            guard let active = try? RoomDeliveryKey(profile: profile, token: token, roomId: context.roomId, scope: context.scope),
                  active.context == context else { throw DomainError.noActiveProfile }
            guard profile.scope != .readonly else {
                throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화에 메시지를 보낼 수 없습니다.")
            }
            let dto: RoomEnvelopeDTO = try await apiClient.postEncoded(
                baseURL: profile.baseURL,
                path: "/api/bots/rooms/\(encodedRoom)/messages",
                data: body,
                bearerToken: token,
                classifyRoomRefusal: true
            )
            guard dto.room.roomId == context.roomId else { throw DomainError.invalidInput("다른 방의 응답이에요.") }
            return SurfaceMapper.room(dto.room)
        }
    }

    public func stopRoom(roomId: String) async throws -> RoomSummary {
        try await stopRoom(roomId: roomId, botId: nil)
    }

    public func stopRoom(roomId: String, botId: String?) async throws -> RoomSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 그룹 대화를 멈출 수 없습니다.")
        }
        let encodedRoom = try encodedSegment(roomId, field: "roomId")
        let cleanBotId = botId?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let cleanBotId, !cleanBotId.isEmpty {
            let dto: RoomEnvelopeDTO = try await apiClient.post(
                baseURL: profile.baseURL,
                path: "/api/bots/rooms/\(encodedRoom)/halt",
                body: StopRoomRequestDTO(botId: cleanBotId),
                bearerToken: token
            )
            return SurfaceMapper.room(dto.room)
        }
        let dto: RoomEnvelopeDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)/stop",
            body: EmptyBody(),
            bearerToken: token
        )
        return SurfaceMapper.room(dto.room)
    }

    public func commitRoomCard(
        roomId: String,
        cardId: String,
        actionKind: RoomCardActionKind,
        optionId: String?,
        params: [String: String]?
    ) async throws -> RoomCardCommitResult {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 카드 작업을 실행할 수 없습니다.")
        }
        let encodedRoom = try encodedSegment(roomId, field: "roomId")
        let encodedCard = try encodedSegment(cardId, field: "cardId")
        let dto: CommitRoomCardResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/rooms/\(encodedRoom)/cards/\(encodedCard)/commit",
            body: CommitRoomCardRequestDTO(
                actionKind: actionKind.rawValue,
                optionId: optionId,
                params: params
            ),
            bearerToken: token
        )
        let resolvedRoom: RoomSummary
        if let room = dto.room {
            resolvedRoom = SurfaceMapper.room(room)
        } else {
            resolvedRoom = try await fetchRoomDetail(roomId: roomId)
        }
        return RoomCardCommitResult(
            room: resolvedRoom,
            execution: SurfaceMapper.roomCardCommitExecution(dto)
        )
    }

    public func deleteBot(botId: String) async throws {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 봇을 삭제할 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        try await apiClient.delete(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)",
            bearerToken: token
        )
    }

    public func fetchDeliverables(botId: String) async throws -> [DeliverableReceipt] {
        try await fetchBotDetail(botId: botId).deliverables
    }

    public func fetchBotDetail(botId: String) async throws -> BotDetailSnapshot {
        let (profile, token) = try await activeContext()
        let encodedBot = try encodedSegment(botId, field: "botId")
        let dto: BotDetailResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)",
            bearerToken: token
        )
        return DtoMapper.mapBotDetail(dto)
    }

    public func fetchBrowserScreenshot(botId: String, artifactId: String) async throws -> Data {
        let (profile, token) = try await activeContext()
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedArtifact = try encodedSegment(artifactId, field: "artifactId")
        let client = apiClient
        let (data, _) = try await assetGate.withPermit {
            try await client.getData(
                baseURL: profile.baseURL,
                path: "/api/bots/\(encodedBot)/browser/screenshots/\(encodedArtifact)",
                bearerToken: token,
                accept: "image/png,image/*"
            )
        }
        return data
    }

    public func resolveBrowserWall(botId: String, action: String, runId: String?) async throws {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 브라우저 작업을 제어할 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let _: BrowserWallResolveResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/browser/wall/resolve",
            body: BrowserWallResolveRequestDTO(action: action, runId: runId),
            bearerToken: token
        )
    }

    public func toggleBotState(botId: String, active: Bool) async throws -> BotSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 봇 상태를 바꿀 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let response: PatchBotResponseDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)",
            body: PatchBotRequestDTO(state: active ? "active" : "paused"),
            bearerToken: token
        )
        return DtoMapper.mapBot(response.bot)
    }

    public func toggleBotRoutine(botId: String, routineId: String, paused: Bool) async throws -> BotRoutineSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 바꿀 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedRoutine = try encodedSegment(routineId, field: "routineId")
        let response: PatchRoutineResponseDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/routines/\(encodedRoutine)",
            body: PatchRoutineRequestDTO(paused: paused),
            bearerToken: token
        )
        if let routine = response.routine {
            return DtoMapper.mapRoutine(routine, fallbackBotId: botId)
        }
        let resolvedPaused = response.paused ?? paused
        return BotRoutineSummary(
            routineId: response.routineId ?? routineId,
            botId: botId,
            state: response.state ?? (resolvedPaused ? "paused" : "enabled"),
            watchDisabled: resolvedPaused
        )
    }

    public func fetchScheduleCalendar(tzOffsetMinutes: Int) async throws -> ScheduleCalendarSnapshot {
        try await fetchScheduleCalendar(tzOffsetMinutes: tzOffsetMinutes, startMs: nil, endMs: nil)
    }

    public func fetchScheduleCalendar(tzOffsetMinutes: Int, startMs: Int64?, endMs: Int64?) async throws -> ScheduleCalendarSnapshot {
        let (profile, token) = try await activeContext()
        var queryItems = [
            URLQueryItem(name: "tzOffsetMinutes", value: String(tzOffsetMinutes)),
            URLQueryItem(name: "upcomingLimit", value: "25"),
        ]
        if let startMs, let endMs, endMs > startMs {
            queryItems.append(URLQueryItem(name: "startMs", value: String(startMs)))
            queryItems.append(URLQueryItem(name: "endMs", value: String(endMs)))
        }
        let response: ScheduleCalendarResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/schedules/calendar",
            queryItems: queryItems,
            bearerToken: token
        )
        return DtoMapper.mapScheduleCalendar(response)
    }

    public func parseNaturalLanguageSchedule(text: String, tzOffsetMinutes: Int) async throws -> ParsedScheduleDraft {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 만들 수 없습니다.")
        }
        let response: ParseScheduleResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/schedules/parse",
            body: ParseScheduleRequestDTO(text: text, tzOffsetMinutes: tzOffsetMinutes),
            bearerToken: token
        )
        return DtoMapper.mapParsedSchedule(response)
    }

    public func previewScheduleNextRuns(_ request: SchedulePreviewRequest) async throws -> SchedulePreviewResponse {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 다음 실행 미리보기를 사용할 수 없습니다.")
        }
        do {
            let response: SchedulePreviewResponseDTO = try await apiClient.post(
                baseURL: profile.baseURL,
                path: "/api/schedules/preview",
                body: SchedulePreviewRequestDTO(request),
                bearerToken: token
            )
            return try DtoMapper.mapSchedulePreview(response, expectedTimezone: request.timezone)
        } catch let error as DomainError {
            switch error {
            case .serverRefused(let code, _):
                let normalized = code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                if normalized == "http_404"
                    || normalized == "http_405"
                    || normalized == "http_501"
                    || normalized == "not_found"
                    || normalized == "method_not_allowed"
                    || normalized == "not_implemented" {
                    throw DomainError.serverRefused(
                        code: "preview_unsupported",
                        message: "연결된 서버가 다음 3회 미리보기를 아직 지원하지 않습니다."
                    )
                }
            case .networkFailure(let raw):
                let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
                if trimmed == "HTTP 404" || trimmed == "HTTP 405" || trimmed == "HTTP 501" {
                    throw DomainError.serverRefused(
                        code: "preview_unsupported",
                        message: "연결된 서버가 다음 3회 미리보기를 아직 지원하지 않습니다."
                    )
                }
            default:
                break
            }
            throw error
        }
    }

    public func createBotRoutine(botId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 만들 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let createPaused = spec.paused ?? true
        let resolvedRule = spec.timezoneRule ?? ScheduleDraftInput.timezoneRuleLocal
        let response: CreateRoutineResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/routines",
            body: CreateRoutineRequestDTO(
                title: spec.title,
                promptMd: spec.promptMd,
                scheduleMode: spec.scheduleMode,
                timeOfDay: spec.timeOfDay,
                daysOfWeek: spec.daysOfWeek,
                dayOfMonth: spec.dayOfMonth,
                intervalMinutes: spec.intervalMinutes,
                intervalHours: spec.intervalHours,
                cron: spec.cron,
                timezone: spec.timezone,
                timezoneRule: resolvedRule,
                deepDrill: spec.deepDrill,
                paused: createPaused
            ),
            bearerToken: token
        )
        if let routine = response.routine {
            return DtoMapper.mapRoutine(routine, fallbackBotId: botId)
        }
        return BotRoutineSummary(
            routineId: response.routineId ?? UUID().uuidString,
            botId: response.botId ?? botId,
            title: spec.title,
            promptMd: spec.promptMd,
            state: createPaused ? "paused" : "enabled",
            watchDisabled: createPaused,
            cron: spec.cron,
            timeOfDay: spec.timeOfDay,
            timezone: spec.timezone,
            timezoneRule: resolvedRule,
            scheduleMode: spec.scheduleMode,
            intervalMinutes: spec.intervalMinutes,
            intervalHours: spec.intervalHours,
            deepDrill: spec.deepDrill
        )
    }

    public func updateBotRoutine(botId: String, routineId: String, spec: RoutineWriteSpec) async throws -> BotRoutineSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 수정할 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedRoutine = try encodedSegment(routineId, field: "routineId")
        let forwardedRule = spec.omitTimezoneRule ? nil : spec.timezoneRule
        let response: PatchRoutineResponseDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/routines/\(encodedRoutine)",
            body: PatchRoutineRequestDTO(
                paused: spec.paused,
                title: spec.title,
                promptMd: spec.promptMd,
                scheduleMode: spec.omitScheduleFields ? nil : spec.scheduleMode,
                timeOfDay: spec.omitScheduleFields ? nil : spec.timeOfDay,
                daysOfWeek: spec.omitScheduleFields ? nil : spec.daysOfWeek,
                dayOfMonth: spec.omitScheduleFields ? nil : spec.dayOfMonth,
                intervalMinutes: spec.omitScheduleFields ? nil : spec.intervalMinutes,
                intervalHours: spec.omitScheduleFields ? nil : spec.intervalHours,
                cron: spec.omitScheduleFields ? nil : spec.cron,
                timezone: spec.omitTimezone ? nil : spec.timezone,
                timezoneRule: forwardedRule,
                deepDrill: spec.omitDeepDrill ? nil : spec.deepDrill
            ),
            bearerToken: token
        )
        if let routine = response.routine {
            return DtoMapper.mapRoutine(routine, fallbackBotId: botId)
        }
        let resolvedPaused = response.paused
            ?? spec.paused
            ?? (response.state?.lowercased() == "paused")
        return BotRoutineSummary(
            routineId: response.routineId ?? routineId,
            botId: botId,
            title: spec.title,
            promptMd: spec.promptMd,
            state: response.state ?? (resolvedPaused ? "paused" : "enabled"),
            watchDisabled: resolvedPaused,
            cron: spec.cron,
            timeOfDay: spec.timeOfDay,
            timezone: spec.timezone,
            timezoneRule: forwardedRule,
            scheduleMode: spec.scheduleMode,
            intervalMinutes: spec.intervalMinutes,
            intervalHours: spec.intervalHours,
            deepDrill: spec.deepDrill
        )
    }

    public func deleteBotRoutine(botId: String, routineId: String) async throws {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 삭제할 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedRoutine = try encodedSegment(routineId, field: "routineId")
        try await apiClient.delete(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/routines/\(encodedRoutine)",
            bearerToken: token
        )
    }

    public func runBotRoutineNow(botId: String, routineId: String) async throws -> String {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 스케줄을 실행할 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedRoutine = try encodedSegment(routineId, field: "routineId")
        let response: RunRoutineResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/routines/\(encodedRoutine)/run",
            body: RunRoutineRequestDTO(),
            bearerToken: token
        )
        return response.runId ?? ""
    }

    public func fetchWorkflowRuns(botId: String?) async throws -> [WorkflowRunSummary] {
        let (profile, token) = try await activeContext()
        var queryItems: [URLQueryItem] = [
            URLQueryItem(name: "includeDelegation", value: "1")
        ]
        if let botId, !botId.isEmpty {
            queryItems.append(URLQueryItem(name: "botId", value: botId))
        }
        let response: WorkflowRunsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/workflows",
            queryItems: queryItems,
            bearerToken: token
        )
        return response.workflows.map(DtoMapper.mapWorkflowRun)
    }

    public func fetchWorkflowHandoffs(runId: String) async throws -> [WorkflowHandoffSummary] {
        let (profile, token) = try await activeContext()
        let encodedRun = try encodedSegment(runId, field: "runId")
        let response: WorkflowRunStepsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/workflows/\(encodedRun)/steps",
            queryItems: [URLQueryItem(name: "includeDelegation", value: "1")],
            bearerToken: token
        )
        return (response.handoffs ?? []).map(DtoMapper.mapWorkflowHandoff)
    }

    public func completeWorkflowHandoff(
        runId: String,
        handoffId: String,
        decision: ApprovalResolution,
        reason: String?
    ) async throws -> WorkflowRunSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 승인하거나 거절할 수 없습니다.")
        }
        let encodedRun = try encodedSegment(runId, field: "runId")
        let encodedHandoff = try encodedSegment(handoffId, field: "handoffId")
        var output: [String: JsonValue] = [
            "decision": .string(decision == .deny ? "deny" : "approve"),
            "approved": .bool(decision != .deny)
        ]
        if let cleaned = Self.cleanedReason(reason) {
            output["reason"] = .string(cleaned)
        }
        let response: CompleteHandoffResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/workflows/\(encodedRun)/handoffs/\(encodedHandoff)/complete",
            queryItems: [URLQueryItem(name: "includeDelegation", value: "1")],
            body: CompleteHandoffRequestDTO(output: output),
            bearerToken: token
        )
        return DtoMapper.mapWorkflowRun(response.workflowRun)
    }

    public func fetchBotTemplates(botId: String?) async throws -> BotTemplatesCatalog {
        let (profile, token) = try await activeContext()
        var queryItems: [URLQueryItem] = []
        if let botId, !botId.isEmpty {
            queryItems.append(URLQueryItem(name: "botId", value: botId))
        }
        let response: BotTemplatesResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/templates",
            queryItems: queryItems,
            bearerToken: token
        )
        return DtoMapper.mapTemplatesCatalog(response)
    }

    public func fetchConnectors() async throws -> [ConnectorHealthSummary] {
        let (profile, token) = try await activeContext()
        let response: ConnectorsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/connectors",
            bearerToken: token
        )
        return response.connectors.map(DtoMapper.mapConnector)
    }

    public func fetchResumableSessions() async throws -> [ResumableSessionSummary] {
        let (profile, token) = try await activeContext()
        let response: ResumableSessionsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/sessions/resumable",
            bearerToken: token
        )
        return (response.sessions ?? []).map(DtoMapper.mapResumableSession)
    }

    public func resumeSessionRecovery(sessionId: String) async throws -> ResumeRecoveryOutcome {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 세션을 재개할 수 없습니다.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let response: ResumeRecoveryResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/resume-recovery",
            body: EmptyBody(),
            bearerToken: token
        )
        return DtoMapper.mapResumeRecoveryOutcome(response, fallbackSessionId: sessionId)
    }

    public func fetchMcpPreview(projectId: String?, botId: String?) async throws -> [McpPreviewServer] {
        let (profile, token) = try await activeContext()
        var queryItems: [URLQueryItem] = []
        if let projectId, !projectId.isEmpty {
            queryItems.append(URLQueryItem(name: "projectId", value: projectId))
        }
        if let botId, !botId.isEmpty {
            queryItems.append(URLQueryItem(name: "botId", value: botId))
        }
        let response: McpPreviewResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/mcp/preview",
            queryItems: queryItems,
            bearerToken: token
        )
        return (response.servers ?? []).map(DtoMapper.mapMcpPreviewServer)
    }

    public func fetchBotIntegrations(botId: String) async throws -> [BotIntegrationItem] {
        let (profile, token) = try await activeContext()
        let encodedBot = try encodedSegment(botId, field: "botId")
        let response: BotIntegrationsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/integrations",
            bearerToken: token
        )
        return response.integrations.enumerated().map { index, item in
            DtoMapper.mapBotIntegration(item, fallbackIndex: index)
        }
    }

    public func fetchBotAutomations(botId: String, limit: Int? = nil) async throws -> [BotAutomationSummary] {
        let (profile, token) = try await activeContext()
        let clampedLimit = BoundedPaging.clampLimit(limit)
        let response: AutomationsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/automations",
            queryItems: [
                URLQueryItem(name: "botId", value: botId),
                URLQueryItem(name: "limit", value: String(clampedLimit))
            ],
            bearerToken: token
        )
        return response.automations.map(DtoMapper.mapAutomation)
    }

    public func fetchBotMessages(botId: String, conversationId: String?) async throws -> BotChatThread {
        let (profile, token) = try await activeContext()
        let encodedBot = try encodedSegment(botId, field: "botId")
        let clampedLimit = BoundedPaging.clampLimit(BoundedPaging.defaultMessagePageLimit)
        var queryItems: [URLQueryItem] = [
            URLQueryItem(name: "limit", value: String(clampedLimit))
        ]
        if let conversationId, !conversationId.isEmpty {
            queryItems.append(URLQueryItem(name: "conversationId", value: conversationId))
        }
        let response: BotChatMessagesResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/messages",
            queryItems: queryItems,
            bearerToken: token
        )
        return DtoMapper.mapBotChatThread(response, fallbackBotId: botId)
    }

    public func stopBotConversation(
        botId: String,
        conversationId: String
    ) async throws {
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_forbidden",
                message: "읽기 전용 기기에서는 대화 답변을 멈출 수 없습니다."
            )
        }
        guard !botId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !conversationId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw DomainError.invalidInput("Invalid bot conversation identifier.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedConversation = try encodedSegment(conversationId, field: "conversationId")
        let response: BotConversationStopResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/conversations/\(encodedConversation)/stop",
            body: EmptyBody(),
            bearerToken: token
        )
        guard response.ok,
              response.botId.utf8.elementsEqual(botId.utf8),
              response.conversationId.utf8.elementsEqual(conversationId.utf8) else {
            throw DomainError.serverRefused(
                code: "invalid_stop_response",
                message: "중단 요청 응답을 확인하지 못했습니다."
            )
        }
    }

    public func fetchRunDiff(runId: String) async throws -> [DiffFile] {
        let (profile, token) = try await activeContext()
        let encodedRun = try encodedSegment(runId, field: "runId")
        let dto: SessionDiffResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedRun)/diff",
            body: SessionDiffScopeRequestDTO(kind: "session"),
            bearerToken: token
        )
        return DtoMapper.mapDiffFiles(dto)
    }

    public func fetchCompletionCheckUsage(for scope: ComposerUsageScope) async throws -> CompletionCheckUsage? {
        struct ChecksResponse: SessionUsageResponse {
            let sessionId: String
            let completionChecks: JsonValue?
        }
        let response: ChecksResponse = try await readSessionUsage(for: scope)
        return CompletionCheckMapper.usage(response.completionChecks)
    }

    public func fetchContextUsage(for scope: ComposerUsageScope) async throws -> ComposerUsage? {
        struct ContextResponse: SessionUsageResponse {
            let sessionId: String
            let contextUsage: ComposerUsage?
        }
        let response: ContextResponse = try await readSessionUsage(for: scope)
        guard let usage = response.contextUsage else { return nil }
        let valid: Bool
        switch usage.usageStatus {
        case "observed":
            valid = (usage.usedTokens ?? -1) >= 0 && (usage.remainingTokens ?? 0) >= 0 && (usage.usedPercent ?? 0) >= 0
        case "unknown":
            valid = usage.usedTokens == nil && usage.remainingTokens == nil && usage.usedPercent == nil
        default:
            valid = false
        }
        guard valid, (usage.contextWindowTokens ?? 0) >= 0 else {
            throw DomainError.invalidInput("컨텍스트 사용량을 확인할 수 없어요.")
        }
        return usage
    }

    private func readSessionUsage<Response: SessionUsageResponse>(for scope: ComposerUsageScope) async throws -> Response {
        let sessionID = scope.sessionID
        let (profile, token) = try await profileStore.roomCredentials()
        guard ComposerUsageScope(profile: profile, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
        let key = try encodedSegment(sessionID, field: "sessionId").replacingOccurrences(of: "%3A", with: ":")
        let response: Response = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/usage/sessions/\(key)",
            bearerToken: token
        )
        guard response.sessionId == sessionID else {
            throw DomainError.invalidInput("다른 대화의 사용량이 도착했어요.")
        }
        guard let active = await profileStore.activeProfile(),
              ComposerUsageScope(profile: active, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
        return response
    }

    public func updateCompactionPolicy(
        for scope: ComposerUsageScope,
        mode: SessionCompactionUpdateMode,
        thresholdPercent: Int?
    ) async throws {
        struct CompactionPatchBody: Encodable, Sendable {
            let autoCompactMode: String
            let autoCompactThresholdPercent: Int?
        }
        let sessionID = scope.sessionID
        guard !sessionID.isEmpty, !sessionID.hasPrefix("bot:"), !sessionID.hasPrefix("room:") else {
            throw DomainError.invalidInput("세션 압축 정책은 프로젝트 세션에서만 설정할 수 있습니다.")
        }
        if mode == .custom {
            guard let thresholdPercent, (1...100).contains(thresholdPercent) else {
                throw DomainError.invalidInput("자동 압축 임계값은 1에서 100 사이 정수여야 합니다.")
            }
        }
        let (profile, token) = try await profileStore.roomCredentials()
        guard ComposerUsageScope(profile: profile, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용 연결에서는 압축 정책을 바꿀 수 없습니다.")
        }
        let encoded = try encodedSegment(sessionID, field: "sessionId")
        let body = CompactionPatchBody(
            autoCompactMode: mode.rawValue,
            autoCompactThresholdPercent: mode == .custom ? thresholdPercent : nil
        )
        let _: SnapshotResponseDTO.SessionDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encoded)",
            body: body,
            bearerToken: token
        )
        guard let active = await profileStore.activeProfile(),
              ComposerUsageScope(profile: active, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
    }

    public func compactSession(sessionId: String, focus: String?) async throws {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        try await compact(ComposerUsageScope(profile: profile, sessionID: sessionId), focus: focus)
    }

    public func compactSessionNow(for scope: ComposerUsageScope) async throws {
        try await compact(scope, focus: nil)
    }

    private func compact(_ scope: ComposerUsageScope, focus: String?) async throws {
        struct CompactBody: Encodable, Sendable {
            let focus: String?
        }
        struct CompactReceipt: Decodable, Sendable {
            let ok: Bool?
        }
        let sessionID = scope.sessionID
        guard !sessionID.isEmpty, !sessionID.hasPrefix("bot:"), !sessionID.hasPrefix("room:") else {
            throw DomainError.invalidInput("수동 문맥 압축은 프로젝트 세션에서만 실행할 수 있습니다.")
        }
        let context = try await profileStore.activeRequestContext()
        let profile = context.profile
        guard ComposerUsageScope(profile: profile, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용 연결에서는 문맥 압축을 실행할 수 없습니다.")
        }
        let encoded = try encodedSegment(sessionID, field: "sessionId")
        let _: CompactReceipt = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encoded)/compact",
            body: CompactBody(focus: focus),
            bearerToken: context.token
        )
        guard let active = await profileStore.activeProfile(),
              ComposerUsageScope(profile: active, sessionID: sessionID) == scope else {
            throw DomainError.invalidInput("연결된 서버가 바뀌었어요.")
        }
    }

    public func fetchComposerModels(for target: ComposerModelTarget) async throws -> [ComposerModel] {
        try await fetchComposerModelCatalog(for: target).models
    }

    public func fetchComposerModelCatalog(for target: ComposerModelTarget) async throws -> ComposerModelCatalog {
        let context = try await profileStore.activeRequestContext()
        let path: String
        switch target {
        case .bot(let id): path = "/api/bots/\(try encodedSegment(id, field: "botId"))/chat-models"
        case .session(let id): path = "/api/sessions/\(try encodedSegment(id, field: "sessionId"))/chat-models"
        }
        return try await profileStore.executeIsolated(context: context) { pinned in
            let catalog: ComposerCatalogDTO = try await apiClient.get(
                baseURL: pinned.profile.baseURL,
                path: path,
                bearerToken: pinned.token
            )
            var discoveryByProvider: [String: ProviderModelDiscoveryStatus] = [:]
            if let modelsList: ProviderModelsListResponseDTO = try? await apiClient.get(
                baseURL: pinned.profile.baseURL,
                path: "/api/providers/models",
                bearerToken: pinned.token
            ) {
                for entry in modelsList.providers ?? [] {
                    guard let rawId = entry.id?.trimmingCharacters(in: .whitespacesAndNewlines),
                          !rawId.isEmpty,
                          let status = entry.capabilities?.modelDiscoveryStatus,
                          status.hasNotice else {
                        continue
                    }
                    discoveryByProvider[rawId.lowercased()] = status
                }
            }
            return ComposerModelCatalog(
                models: catalog.models,
                omitted: catalog.omitted,
                discoveryByProvider: discoveryByProvider
            )
        }
    }

    public func fetchModelPreferences() async throws -> ModelPreferences {
        let (profile, token) = try await activeContext()
        let settings: DeskSettingsDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/settings",
            bearerToken: token
        )
        return settings.models?.domain ?? .empty
    }

    public func sendBotPrompt(botId: String, prompt: String, model: ComposerModel? = nil) async throws -> String? {
        try await sendBotPrompt(botId: botId, prompt: prompt, model: model, attachments: [])
    }

    public func sendBotPrompt(
        botId: String,
        prompt: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String? {
        try await sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: nil,
            model: model,
            attachments: attachments
        ).linkedRunId
    }

    public func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = []
    ) async throws -> BotChatSendResult {
        try await sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: conversationId,
            model: model,
            attachments: attachments,
            deepDrill: nil
        )
    }

    public func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        deepDrill: Bool? = nil
    ) async throws -> BotChatSendResult {
        try await sendBotChatMessage(
            botId: botId,
            prompt: prompt,
            conversationId: conversationId,
            model: model,
            attachments: attachments,
            deepDrill: deepDrill,
            materialRef: nil
        )
    }

    public func sendBotChatMessage(
        botId: String,
        prompt: String,
        conversationId: String? = nil,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft] = [],
        deepDrill: Bool? = nil,
        materialRef: MaterialRef?
    ) async throws -> BotChatSendResult {
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            if materialRef != nil {
                throw DomainError.serverRefused(
                    code: "readonly_forbidden",
                    message: MaterialSendRefusalKind.readonlyForbidden.userFacingMessageKo
                )
            }
            throw DomainError.serverRefused(code: "mobile_forbidden", message: "읽기 전용 기기에서는 메시지를 보낼 수 없습니다.")
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let normalizedConversationId = BotMessageMergePolicy.normalizedId(conversationId)
        let encodedAttachments = attachments.isEmpty ? nil : attachments.map(ChatAttachmentUploadDTO.init)
        let response: BotChatReceipt = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/messages",
            body: BotChatRequest(
                content: prompt,
                conversationId: normalizedConversationId,
                clientMessageId: UUID().uuidString,
                modelSelection: model.flatMap { $0.isDefaultReset ? nil : ComposerSelectionDTO($0) },
                attachments: encodedAttachments,
                deepDrill: deepDrill,
                materialRef: materialRef
            ),
            bearerToken: token
        )
        return DtoMapper.mapBotChatSendResult(
            response,
            fallbackBotId: botId,
            fallbackConversationId: normalizedConversationId
        )
    }

    public func fetchBotResultChecklist(botId: String, blockId: String) async throws -> BotResultChecklistSnapshot {
        let (profile, token) = try await activeContext()
        guard BotResultChecklistValidator.isValidIdentifier(blockId) else {
            throw DomainError.serverRefused(
                code: "invalid_checklist_input",
                message: BotResultChecklistRefusalKind.invalidInput.userFacingMessageKo
            )
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedBlock = try encodedSegment(blockId, field: "blockId")
        let dto: BotResultChecklistResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/result-checklists/\(encodedBlock)",
            bearerToken: token
        )
        return try dto.toDomain(botId: botId, blockId: blockId)
    }

    public func toggleBotResultChecklistItem(
        botId: String,
        blockId: String,
        itemId: String,
        checked: Bool,
        conversationId: String?
    ) async throws -> BotResultChecklistSnapshot {
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "readonly_forbidden",
                message: BotResultChecklistRefusalKind.readonlyForbidden.userFacingMessageKo
            )
        }
        guard BotResultChecklistValidator.isValidIdentifier(blockId),
              BotResultChecklistValidator.isValidIdentifier(itemId) else {
            throw DomainError.serverRefused(
                code: "invalid_checklist_input",
                message: BotResultChecklistRefusalKind.invalidInput.userFacingMessageKo
            )
        }
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedBlock = try encodedSegment(blockId, field: "blockId")
        let encodedItem = try encodedSegment(itemId, field: "itemId")
        let normalizedConversationId = BotMessageMergePolicy.normalizedId(conversationId)
        let dto: BotResultChecklistResponseDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/bots/\(encodedBot)/result-checklists/\(encodedBlock)/items/\(encodedItem)",
            body: ToggleBotResultChecklistItemRequestDTO(
                checked: checked,
                conversationId: normalizedConversationId
            ),
            bearerToken: token
        )
        return try dto.toDomain(botId: botId, blockId: blockId)
    }

    public func fetchMcpInstalls() async throws -> [McpInstallSummary] {
        let (profile, token) = try await activeContext()
        let dto: McpInstallsResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/mcp-marketplace/installs",
            bearerToken: token
        )
        return dto.installs.map(DtoMapper.mapMcpInstall)
    }

    public func toggleBotMcpInstall(installId: String, botId: String, enabled: Bool) async throws -> McpInstallSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_forbidden", message: "읽기 전용 세션에서는 MCP 연결을 바꿀 수 없습니다.")
        }
        let encodedId = try encodedSegment(installId, field: "installId")
        let response: McpInstallEnvelopeDTO = try await apiClient.patch(
            baseURL: profile.baseURL,
            path: "/api/mcp-marketplace/installs/\(encodedId)",
            body: McpInstallToggleRequestDTO(enabled: enabled, botId: botId),
            bearerToken: token
        )
        return DtoMapper.mapMcpInstall(response.install)
    }

    public func fetchPendingApprovals() async throws -> [ApprovalRequest] {
        try await fetchPendingApprovalsWithWarning().approvals
    }

    public func fetchPendingApprovalsWithWarning() async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?) {
        try await profileStore.executeIsolated { context in
            try await fetchPendingApprovalsWithWarning(in: context)
        }
    }

    func fetchPendingApprovals(in context: HostRequestContext) async throws -> [ApprovalRequest] {
        try await fetchPendingApprovalsWithWarning(in: context).approvals
    }

    func fetchPendingApprovalsWithWarning(in context: HostRequestContext) async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?) {
        let answer = try await apiClient.getData(
            baseURL: context.profile.baseURL,
            path: "/api/bots/approvals",
            queryItems: [URLQueryItem(name: "status", value: "pending")],
            bearerToken: context.token,
            accept: "application/json",
            classifyApprovalRead: true
        )
        let dto = try apiClient.decode(ApprovalsListResponseDTO.self, from: answer.data)
        try await profileStore.verifyContextActive(context)
        var results = OutboundSendMapper.approvals(dto, body: answer.data)
        let openInbox: [InboxItemDTO]?
        do {
            openInbox = try await apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/inbox",
                queryItems: [URLQueryItem(name: "status", value: "open")],
                bearerToken: context.token,
                classifyApprovalRead: true
            )
        } catch let error as DomainError where error.revokesApprovalAccess {
            throw error
        } catch {
            openInbox = nil
        }
        if let inboxItems = openInbox {
            try await profileStore.verifyContextActive(context)
            let approvalInboxItems = inboxItems
                .filter {
                    let kind = $0.kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    let status = $0.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    return (kind == "approval" || kind == "pr_review") && status == "open"
                }
                .map(DtoMapper.mapInboxApproval)
            results.append(contentsOf: approvalInboxItems)
        }
        try await profileStore.verifyContextActive(context)
        var toolApprovalsWarning: String?
        do {
            results += try await pendingTools(in: context)
        } catch let error as DomainError where error.revokesApprovalAccess {
            throw error
        } catch let error as DomainError {
            toolApprovalsWarning = UserFacingCopy.errorMessageKo(error)
        }
        try Task.checkCancellation()
        try await profileStore.verifyContextActive(context)
        return (results, toolApprovalsWarning)
    }

    public func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool,
        denialReason: String?
    ) async throws -> ApprovalOutcome {
        let (profile, token) = try await activeContext()
        switch approval.source {
        case .stoppedRun:
            return try await StoppedRunCancel.send(approval, decision: decision, api: apiClient, baseURL: profile.baseURL, token: token)
        case .sessionTool:
            guard decision != .approve || biometricAttested else { throw DomainError.biometricRequired }
            return try await submitToolDecision(approval, decision: decision, reason: Self.cleanedReason(denialReason))
        case .decisionInbox:
            if let target = approval.runAction {
                guard decision == .approve else {
                    throw DomainError.serverRefused(code: "af_reject_unsupported", message: UserFacingCopy.runApprovalHasNoReject)
                }
                return try await approveRun(target, approvalId: approval.id)
            }
            guard !approval.needsRunScreen else {
                throw DomainError.serverRefused(code: "af_action_missing", message: UserFacingCopy.runApprovalNeedsRunScreen)
            }
            let mappedDecision: String
            let expectedStatus: String
            switch decision {
            case .approve:
                mappedDecision = "allow_once"
                expectedStatus = "resolved"
            case .deny:
                mappedDecision = "deny"
                expectedStatus = "dismissed"
            }
            let cleanedReason = decision == .deny ? Self.cleanedReason(denialReason) : nil
            let responsePayload = RuntimeApprovalResponseDTO(
                kind: "approval",
                decision: mappedDecision,
                decidedBy: "user",
                message: cleanedReason
            )
            struct SessionRespondApprovalRequestDTO: Encodable, Sendable {
                let requestId: String
                let response: RuntimeApprovalResponseDTO
            }
            struct SessionRespondApprovalResponseDTO: Decodable, Sendable {
                let ok: Bool?
                let status: String?
            }
            do {
                if let sessionId = approval.inboxSessionId,
                   !sessionId.isEmpty,
                   let requestId = approval.inboxRequestId,
                   !requestId.isEmpty {
                    let encodedSession = try encodedSegment(sessionId, field: "sessionId")
                    let response: SessionRespondApprovalResponseDTO = try await apiClient.post(
                        baseURL: profile.baseURL,
                        path: "/api/sessions/\(encodedSession)/respond",
                        body: SessionRespondApprovalRequestDTO(
                            requestId: requestId,
                            response: responsePayload
                        ),
                        bearerToken: token
                    )
                    let accepted = response.status == expectedStatus || (response.status == nil && response.ok == true)
                    return ApprovalOutcome(
                        approvalId: approval.id,
                        decision: decision,
                        acceptedByServer: accepted,
                        refusalCode: nil,
                        message: "Resolved on Desk; awaiting next authoritative snapshot."
                    )
                }
                if PmWorkTasksContract.isWorkRequestId(approval.id) {
                    return ApprovalOutcome(
                        approvalId: approval.id,
                        decision: decision,
                        acceptedByServer: false,
                        refusalCode: "invalid_request",
                        message: "작업 요청의 대화 정보가 없어 답할 수 없어요."
                    )
                }
                let encodedId = try encodedSegment(approval.id, field: "approvalId")
                let response: ResolveInboxResponseDTO = try await apiClient.post(
                    baseURL: profile.baseURL,
                    path: "/api/inbox/\(encodedId)/resolve",
                    body: ResolveInboxRequestDTO(
                        response: responsePayload,
                        status: expectedStatus
                    ),
                    bearerToken: token
                )
                return ApprovalOutcome(
                    approvalId: approval.id,
                    decision: decision,
                    acceptedByServer: response.status == expectedStatus || (response.status == nil && response.id != nil),
                    refusalCode: nil,
                    message: "Resolved on Nara; awaiting next authoritative snapshot."
                )
            } catch DomainError.serverRefused(let code, let message) {
                return ApprovalOutcome(
                    approvalId: approval.id,
                    decision: decision,
                    acceptedByServer: false,
                    refusalCode: code,
                    message: message
                )
            }

        case .botApproval:
            let ticketAction = decision == .deny ? "deny" : "approve"
            do {
                let issued: IssueTicketResponseDTO = try await apiClient.post(
                    baseURL: profile.baseURL,
                    path: "/api/bots/tickets/issue",
                    body: IssueTicketRequestDTO(
                        approvalId: approval.id,
                        cardId: approval.cardId,
                        action: ticketAction,
                        payloadSha256: approval.payloadSha256,
                        policyEpoch: approval.policyEpoch,
                        biometricVerified: biometricAttested
                    ),
                    bearerToken: token
                )
                // Financial and destructive approvals need a single-use challenge bound to this ticket.
                // The biometric prompt signs the server's payload with the hardware key; nothing is
                // dispatched when the prompt is cancelled or the key cannot sign.
                var challengeId: String?
                var signature: String?
                if decision != .deny, approval.requiresBiometric {
                    guard let ticketId = Self.ticketId(of: issued.ticket) else {
                        throw DomainError.networkFailure("호스트가 티켓 ID를 돌려주지 않았습니다.")
                    }
                    let challenge: BiometricChallengeResponseDTO = try await apiClient.post(
                        baseURL: profile.baseURL,
                        path: "/api/bots/tickets/biometric-challenge",
                        body: BiometricChallengeRequestDTO(ticketId: ticketId),
                        bearerToken: token
                    )
                    switch await signer.sign(payload: challenge.signingPayload, reason: approval.biometricReason(for: decision)) {
                    case .success(let value):
                        signature = value
                    case .failure(let error):
                        throw error
                    }
                    challengeId = challenge.biometricChallengeId
                }
                let reason = decision == .deny ? Self.cleanedReason(denialReason) : nil
                let dispatched: DispatchTicketResponseDTO = try await apiClient.post(
                    baseURL: profile.baseURL,
                    path: "/api/bots/tickets/dispatch",
                    body: DispatchTicketRequestDTO(
                        kind: "ticket",
                        ticket: issued.ticket,
                        reason: reason,
                        biometricChallengeId: challengeId,
                        biometricSignature: signature
                    ),
                    bearerToken: token
                )
                return ApprovalOutcome(
                    approvalId: approval.id,
                    decision: decision,
                    acceptedByServer: dispatched.dispatched,
                    refusalCode: nil,
                    message: Self.dispatchMessage(dispatched, sentReason: reason != nil)
                )
            } catch DomainError.serverRefused(let code, let message) {
                return mapTicketRefusalOutcome(
                    approvalId: approval.id,
                    decision: decision,
                    code: code,
                    message: message
                )
            }
        }
    }

    private static func ticketId(of ticket: JsonValue) -> String? {
        if case .object(let fields) = ticket, case .string(let id)? = fields["ticketId"], !id.isEmpty {
            return id
        }
        return nil
    }

    /// The server accepts 1...2000 characters; an empty note is not sent.
    private static func cleanedReason(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else { return nil }
        return String(trimmed.prefix(2000))
    }

    private static func dispatchMessage(_ response: DispatchTicketResponseDTO, sentReason: Bool) -> String {
        if sentReason {
            return response.reworkInstructionRecorded == true
                ? "거절했고, 이유를 재작업 지시로 전달했습니다."
                : "거절은 접수됐지만 이유는 전달되지 않았습니다. 진행 중인 run이 없습니다."
        }
        return response.domainEffect ?? "Dispatched signed approval ticket to Nara."
    }

    public func submitGenUi(botId: String, blockId: String, values: [String: String]) async throws -> GenUiSubmission {
        try await submitGenUi(host: activeContext().profile, botId: botId, blockId: blockId, values: values)
    }

    public func submitGenUi(
        host: RemoteHostProfile, botId: String, blockId: String, values: [String: String]
    ) async throws -> GenUiSubmission {
        let context = try await profileStore.boundRequestContext(for: host, requireWrite: true, requireToken: false)
        return try await submitGenUi((context.profile, context.token), botId: botId, blockId: blockId, values: values)
    }

    private func submitGenUi(
        _ context: (profile: RemoteHostProfile, token: String?), botId: String, blockId: String, values: [String: String]
    ) async throws -> GenUiSubmission {
        let (profile, token) = context
        let encodedBot = try encodedSegment(botId, field: "botId")
        let encodedBlock = try encodedSegment(blockId, field: "blockId")
        let thread = GenUiThread(hostId: profile.id, botId: botId)
        guard await genUiAuthority.beginSubmission(thread, blockId: blockId) else {
            throw DomainError.invalidInput("카드 상태를 다시 확인하고 있어 아직 보낼 수 없습니다.")
        }
        do {
            let response: GenUiSubmitResponseDTO = try await apiClient.post(
                baseURL: profile.baseURL,
                path: "/api/bots/\(encodedBot)/genui/\(encodedBlock)/submit",
                body: GenUiSubmitRequestDTO(values: values),
                bearerToken: token
            )
            await genUiAuthority.finishSubmission(thread, blockId: blockId, accepted: true)
            return GenUiSubmission(blockId: response.blockId, approvalId: response.approvalId, cardId: response.cardId)
        } catch {
            await genUiAuthority.finishSubmission(thread, blockId: blockId, accepted: false)
            throw error
        }
    }

    private func mapTicketRefusalOutcome(
        approvalId: String,
        decision: ApprovalResolution,
        code: String,
        message: String
    ) -> ApprovalOutcome {
        let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
        let isGenericStatus = trimmed.isEmpty || trimmed.hasPrefix("Server returned status ")
        let detail: String
        switch code {
        case "biometric_verification_required":
            detail = isGenericStatus
                ? "Biometric verification is required for remote mobile approval."
                : trimmed
        case "mobile_readonly", "mobile_scope_denied":
            detail = isGenericStatus
                ? "Read-only mobile session cannot approve or deny bot actions."
                : trimmed
        case "desktop_owner_required":
            detail = isGenericStatus
                ? "This bot approval requires the desktop owner session."
                : trimmed
        default:
            detail = trimmed.isEmpty ? "Server refused approval (\(code))." : trimmed
        }
        return ApprovalOutcome(
            approvalId: approvalId,
            decision: decision,
            acceptedByServer: false,
            refusalCode: code,
            message: detail
        )
    }

    package func workspace(for profile: RemoteHostProfile) -> WorkspaceClient {
        WorkspaceClient(api: apiClient, profiles: profileStore, host: profile, realtime: realtimeClient)
    }

    public func fetchProjects() async throws -> [ProjectSummary] {
        try await fetchProjectsWithCapabilities().projects
    }

    public func fetchProjectsWithCapabilities() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities) {
        let loaded = try await fetchProjectsSnapshot()
        return (projects: loaded.projects, capabilities: loaded.capabilities)
    }

    public func fetchProjectsSnapshot() async throws -> (projects: [ProjectSummary], capabilities: PhaseBServerCapabilities, projectlessSessions: [ProjectSessionSummary]) {
        let (profile, token) = try await activeContext()
        let snapshot: SnapshotResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/snapshot",
            bearerToken: token
        )
        return (
            projects: DtoMapper.mapRegisteredProjects(snapshot),
            capabilities: DtoMapper.mapPhaseBCapabilities(snapshot.capabilities),
            projectlessSessions: DtoMapper.mapProjectlessSessions(snapshot)
        )
    }

    public func fetchServerCapabilities() async throws -> PhaseBServerCapabilities {
        try await fetchProjectsWithCapabilities().capabilities
    }

    public func fetchProjectMaterials(
        projectId: String,
        limit: Int = 20,
        query: String? = nil
    ) async throws -> ProjectMaterialListResult {
        let (profile, token) = try await activeContext()
        let encodedProject = try encodedSegment(projectId, field: "projectId")
        let clampedLimit = min(max(1, limit), 50)
        var queryItems = [URLQueryItem(name: "limit", value: String(clampedLimit))]
        if let query, !query.isEmpty {
            queryItems.append(URLQueryItem(name: "q", value: query))
        }
        let dto: ProjectMaterialsListResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/projects/\(encodedProject)/materials",
            queryItems: queryItems,
            bearerToken: token
        )
        return dto.toDomain(fallbackProjectId: projectId)
    }

    public func fetchProjectMaterialPreview(
        projectId: String,
        materialId: String,
        forSend: Bool = false
    ) async throws -> ProjectMaterialPreview {
        let (profile, token) = try await activeContext()
        if forSend && profile.scope == .readonly {
            throw DomainError.serverRefused(
                code: "readonly_forbidden",
                message: MaterialSendRefusalKind.readonlyForbidden.userFacingMessageKo
            )
        }
        guard !materialId.isEmpty,
              !materialId.contains("/"),
              !materialId.contains("\\"),
              !materialId.contains(".."),
              !materialId.contains("\0") else {
            throw DomainError.invalidInput("Invalid materialId.")
        }
        let encodedProject = try encodedSegment(projectId, field: "projectId")
        let encodedMaterial = try encodedSegment(materialId, field: "materialId")
        let dto: ProjectMaterialPreviewResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/projects/\(encodedProject)/materials/\(encodedMaterial)",
            queryItems: [URLQueryItem(name: "forSend", value: forSend ? "true" : "false")],
            bearerToken: token
        )
        return dto.toDomain()
    }

    public func createSession(_ input: CreateSessionInput) async throws -> ProjectSessionSummary {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(
                code: "readonly_forbidden",
                message: MaterialSendRefusalKind.readonlyForbidden.userFacingMessageKo
            )
        }
        let response: CreateSessionResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions",
            body: CreateSessionRequestDTO(input: input),
            bearerToken: token
        )
        if let sessionDto = response.session {
            return DtoMapper.mapProjectSession(sessionDto)
        }
        if let sessionId = response.sessionId, !sessionId.isEmpty {
            return ProjectSessionSummary(
                id: sessionId,
                projectId: input.projectId ?? "",
                title: input.title ?? "새 대화",
                status: response.status ?? "started",
                role: input.role ?? "pm"
            )
        }
        throw DomainError.serverRefused(code: "invalid_response", message: "새 세션 정보를 읽지 못했습니다.")
    }

    public func fetchSessionDetail(sessionId: String) async throws -> ProjectSessionDetail {
        let context = try await profileStore.activeRequestContext()
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        return try await profileStore.executeIsolated(context: context) { pinned in
            let body = try await apiClient.getData(
                baseURL: pinned.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/snapshot",
                queryItems: [URLQueryItem(name: "turns", value: "20")],
                bearerToken: pinned.token,
                accept: "application/json",
                classifySessionRead: true
            ).data
            let snapshotDto = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: body) {
                try apiClient.decode(SessionDetailResponseDTO.self, from: $0)
            }
            var mergedQueuedMessages = snapshotDto.queuedMessages
            if mergedQueuedMessages == nil {
                do {
                    let queueResponse: QueueMutationResponseDTO = try await apiClient.get(
                        baseURL: pinned.profile.baseURL,
                        path: "/api/sessions/\(encodedSession)/queue",
                        bearerToken: pinned.token
                    )
                    mergedQueuedMessages = queueResponse.messages
                } catch is CancellationError {
                    throw CancellationError()
                } catch DomainError.unauthorized {
                    throw DomainError.unauthorized
                } catch {
                    mergedQueuedMessages = snapshotDto.queuedMessages
                }
            }
            var mergedWorkTasks = snapshotDto.workTasks
            let sessionRole = snapshotDto.session?.role?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let hasParentSession = snapshotDto.session?.parentSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
            if mergedWorkTasks == nil,
               sessionRole == "pm" || hasParentSession {
                do {
                    mergedWorkTasks = try await apiClient.get(
                        baseURL: pinned.profile.baseURL,
                        path: "/api/sessions/\(encodedSession)/work-tasks",
                        bearerToken: pinned.token
                    )
                } catch is CancellationError {
                    throw CancellationError()
                } catch DomainError.unauthorized {
                    throw DomainError.unauthorized
                } catch {
                    mergedWorkTasks = nil
                }
            }
            let dto = SessionDetailResponseDTO(
                session: snapshotDto.session,
                items: snapshotDto.items,
                turns: snapshotDto.turns,
                queuedMessages: mergedQueuedMessages,
                activeTodoPlan: snapshotDto.activeTodoPlan,
                turnTiming: snapshotDto.turnTiming,
                workTasks: mergedWorkTasks,
                hasMoreTurns: snapshotDto.hasMoreTurns,
                earlierTurns: snapshotDto.earlierTurns
            )
            let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: sessionId)
            guard let afRun = detail.session.afRun, !afRun.isEmpty else {
                return detail.resolvingCardState(session: detail.session, isResolved: detail.session.linkedCardState != nil)
            }
            do {
                let snapshot: SnapshotResponseDTO = try await apiClient.get(
                    baseURL: pinned.profile.baseURL,
                    path: "/api/snapshot",
                    bearerToken: pinned.token
                )
                let resolvedCardState = DtoMapper.mapAfRunStates(snapshot.af).byRun[afRun]
                return detail.resolvingCardState(session: detail.session.withLinkedCardState(resolvedCardState), isResolved: true)
            } catch is CancellationError {
                throw CancellationError()
            } catch {
                return detail.resolvingCardState(session: detail.session, isResolved: detail.session.linkedCardState != nil)
            }
        }
    }

    public func fetchEarlierTurns(sessionId: String, beforeTurnId: String) async throws -> ProjectSessionDetail {
        let context = try await profileStore.activeRequestContext()
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        return try await profileStore.executeIsolated(context: context) { pinned in
            let body = try await apiClient.getData(
                baseURL: pinned.profile.baseURL,
                path: "/api/sessions/\(encodedSession)/snapshot",
                queryItems: [
                    URLQueryItem(name: "turns", value: "20"),
                    URLQueryItem(name: "before", value: beforeTurnId)
                ],
                bearerToken: pinned.token,
                accept: "application/json",
                classifySessionRead: true
            ).data
            let dto = try SessionDetailResponseDTO.isolatingGenuiBlocks(in: body) {
                try apiClient.decode(SessionDetailResponseDTO.self, from: $0)
            }
            return DtoMapper.mapSessionDetail(dto, fallbackSessionId: sessionId)
        }
    }

    public func sendSessionMessage(sessionId: String, text: String, model: ComposerModel? = nil) async throws -> String {
        try await sendSessionMessage(sessionId: sessionId, text: text, model: model, attachments: [])
    }

    public func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft]
    ) async throws -> String {
        try await sendSessionMessage(
            sessionId: sessionId,
            text: text,
            model: model,
            attachments: attachments,
            materialRef: nil
        )
    }

    public func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> String {
        try await sendSessionMessage(
            sessionId: sessionId,
            text: text,
            model: model,
            attachments: attachments,
            materialRef: materialRef,
            quoteRefs: [],
            excludeMemoryIds: [],
            clientMessageId: nil
        )
    }

    public func sendSessionMessage(
        sessionId: String,
        text: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        clientMessageId: String?
    ) async throws -> String {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 대화에 메시지를 보낼 수 없습니다.")
        }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || !attachments.isEmpty else {
            throw DomainError.invalidInput("메시지를 입력하세요.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let effectiveText = materialRef == nil ? trimmed : text
        let canonicalQuotes = ConversationRecallPolicy.canonicalizeQuoteRefs(quoteRefs)
        let cleanExcludes = try ConversationRecallPolicy.validateExcludeMemoryIds(excludeMemoryIds)
        let usesRecall = !canonicalQuotes.isEmpty || !cleanExcludes.isEmpty
        let resolvedClientMessageId = SessionClientMessageIdPolicy.resolve(clientMessageId)
        let response: SendSessionMessageResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/messages",
            body: SendSessionMessageRequestDTO(
                text: effectiveText,
                model: model,
                attachments: attachments,
                materialRef: materialRef,
                quoteRefs: canonicalQuotes.isEmpty ? nil : canonicalQuotes,
                excludeMemoryIds: cleanExcludes.isEmpty ? nil : cleanExcludes,
                clientMessageId: resolvedClientMessageId
            ),
            bearerToken: token,
            classifyRecallSend: usesRecall
        )
        SentSessionCapture.current?.record(response.sessionId)
        return response.status ?? "sent"
    }

    public func interruptSession(sessionId: String) async throws -> String {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 대화를 멈출 수 없습니다.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let response: SendSessionMessageResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/interrupt",
            body: EmptyBody(),
            bearerToken: token
        )
        return response.status ?? "interrupted"
    }

    public func sendQueuedMessageNow(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]? {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 대기 말을 보낼 수 없습니다.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let encodedMessage = try encodedSegment(messageId, field: "messageId")
        let response: QueueMutationResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/queue/\(encodedMessage)/send-now",
            body: EmptyBody(),
            bearerToken: token
        )
        return response.messages?.map { DtoMapper.mapQueuedMessage($0, fallbackSessionId: sessionId) }
    }

    public func deleteQueuedMessage(sessionId: String, messageId: String) async throws -> [QueuedSessionMessage]? {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 대기 말을 취소할 수 없습니다.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let encodedMessage = try encodedSegment(messageId, field: "messageId")
        let response: QueueMutationResponseDTO = try await apiClient.delete(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/queue/\(encodedMessage)",
            bearerToken: token
        )
        return response.messages?.map { DtoMapper.mapQueuedMessage($0, fallbackSessionId: sessionId) }
    }

    public func respondToSessionQuestion(
        sessionId: String,
        requestId: String,
        response: SessionQuestionResponse
    ) async throws {
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 질문에 답할 수 없습니다."
            )
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let _: SendSessionMessageResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/respond",
            body: SessionQuestionResponseRequestDTO(requestId: requestId, response: response),
            bearerToken: token
        )
    }

    public func stopSubagent(
        sessionId: String,
        itemId: String,
        controlId: String
    ) async throws -> SubagentStopStatus {
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 하위 에이전트를 멈출 수 없습니다."
            )
        }
        let trimmedItemId = itemId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedItemId.isEmpty,
              !controlId.isEmpty,
              controlId.trimmingCharacters(in: .whitespacesAndNewlines) == controlId else {
            throw DomainError.invalidInput("유효한 하위 에이전트 제어 정보가 없습니다.")
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let response: StopSubagentResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/subagents/stop",
            body: StopSubagentRequestDTO(itemId: trimmedItemId, controlId: controlId),
            bearerToken: token
        )
        switch response.status?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "requested":
            return .requested
        default:
            return .unknown
        }
    }

    public func createSideChat(
        sessionId: String,
        turnId: String?,
        question: String?
    ) async throws -> ProjectSessionSummary {
        struct SideChatRequestDTO: Encodable, Sendable {
            let turnId: String?
            let question: String?
        }
        struct SideChatResponseDTO: Decodable, Sendable {
            let sessionId: String?
            let session: SnapshotResponseDTO.SessionDTO?
        }
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 곁가지 질문을 시작할 수 없습니다."
            )
        }
        let encodedSession = try encodedSegment(sessionId, field: "sessionId")
        let cleanTurnId = turnId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanQuestion = question?.trimmingCharacters(in: .whitespacesAndNewlines)
        let response: SideChatResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/sessions/\(encodedSession)/side-chat",
            body: SideChatRequestDTO(
                turnId: (cleanTurnId?.isEmpty == false) ? cleanTurnId : nil,
                question: (cleanQuestion?.isEmpty == false) ? cleanQuestion : nil
            ),
            bearerToken: token
        )
        if let sessionDto = response.session {
            return DtoMapper.mapProjectSession(sessionDto)
        }
        if let newId = response.sessionId, !newId.isEmpty {
            return ProjectSessionSummary(id: newId, projectId: "", title: "곁가지 질문", status: "idle", isSideChat: true)
        }
        throw DomainError.serverRefused(code: "invalid_response", message: "곁가지 대화 정보를 받지 못했습니다.")
    }

    public func sendProjectPmMessage(projectId: String, text: String) async throws -> String {
        struct PmMessageRequestDTO: Encodable, Sendable {
            let input: OrchestratorInput
            let whenBusy: String
        }
        struct PmMessageResponseDTO: Decodable, Sendable {
            let status: String?
        }
        let (profile, token) = try await activeContext()
        guard profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 PM에게 전달할 수 없습니다."
            )
        }
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw DomainError.invalidInput("전달할 내용이 없습니다.")
        }
        let encodedProject = try encodedSegment(projectId, field: "projectId")
        let response: PmMessageResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/orchestration/projects/\(encodedProject)/pm/messages",
            body: PmMessageRequestDTO(
                input: OrchestratorInput(text: trimmed, attachments: []),
                whenBusy: "queue"
            ),
            bearerToken: token
        )
        return response.status ?? "queued"
    }

    public func fetchIssues(projectId: String) async throws -> [IssueSummary] {
        let (profile, token) = try await activeContext()
        let encodedProject = try encodedSegment(projectId, field: "projectId")
        let limit = BoundedPaging.clampLimit(nil)
        let dto: GithubIssuesResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/projects/\(encodedProject)/github/issues",
            queryItems: [
                URLQueryItem(name: "state", value: "open"),
                URLQueryItem(name: "limit", value: String(limit))
            ],
            bearerToken: token
        )
        return DtoMapper.mapIssues(dto)
    }

    public func resolveOrchestratorSession() async throws -> ProjectSessionSummary {
        let (profile, token) = try await activeContext()
        let dto: OrchestratorSessionResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/orchestration/orchestrator",
            bearerToken: token
        )
        guard let sessionDto = dto.session else {
            throw DomainError.serverRefused(code: "invalid_response", message: "Nara 대화를 찾지 못했습니다.")
        }
        return DtoMapper.mapProjectSession(sessionDto)
    }

    public func sendOrchestratorPrompt(_ prompt: String, model: ComposerModel? = nil) async throws -> OrchestratorPromptReceipt {
        try await sendOrchestratorPrompt(prompt, model: model, attachments: [])
    }

    public func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft]
    ) async throws -> OrchestratorPromptReceipt {
        try await sendOrchestratorPrompt(
            prompt,
            model: model,
            attachments: attachments,
            materialRef: nil
        )
    }

    public func sendOrchestratorPrompt(
        _ prompt: String,
        model: ComposerModel? = nil,
        attachments: [ChatAttachmentDraft],
        materialRef: MaterialRef?
    ) async throws -> OrchestratorPromptReceipt {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            if materialRef != nil {
                throw DomainError.serverRefused(
                    code: "readonly_forbidden",
                    message: MaterialSendRefusalKind.readonlyForbidden.userFacingMessageKo
                )
            }
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 대화에 메시지를 보낼 수 없습니다.")
        }
        let trimmed = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty || !attachments.isEmpty else {
            throw DomainError.invalidInput("메시지를 입력하세요.")
        }
        if let materialRef {
            let session = try await resolveOrchestratorSession()
            let sent = try await SentSessionCapture.send(to: session.id) {
                try await self.sendSessionMessage(
                    sessionId: session.id,
                    text: prompt,
                    model: model,
                    attachments: attachments,
                    materialRef: materialRef
                )
            }
            return OrchestratorPromptReceipt(
                sessionId: sent.movedTo ?? session.id,
                turnId: nil,
                status: sent.status
            )
        }
        let response: OrchestratorMessageResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/orchestration/orchestrator/messages",
            body: OrchestratorMessageRequestDTO(
                input: OrchestratorInput(text: trimmed, attachments: attachments),
                whenBusy: "queue",
                model: model
            ),
            bearerToken: token
        )
        return OrchestratorPromptReceipt(
            sessionId: response.sessionId,
            turnId: response.turnId,
            itemId: response.itemId,
            clientMessageId: response.clientMessageId,
            status: response.status ?? "sent"
        )
    }

    public func sendHomeProjectRequest(_ input: HomeProjectRequestInput) async throws -> HomeProjectRequestResult {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 요청을 보낼 수 없습니다.")
        }
        guard !input.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw DomainError.invalidInput("메시지를 입력하세요.")
        }
        let targetProjectId = input.targetProjectId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let projectName = input.projectName?.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanTargetProjectId = (targetProjectId?.isEmpty == false) ? targetProjectId : nil
        let cleanProjectName = (projectName?.isEmpty == false) ? projectName : nil
        guard cleanTargetProjectId != nil || cleanProjectName != nil else {
            throw DomainError.invalidInput("대상 프로젝트를 선택하세요.")
        }
        let dto: HomeProjectRequestResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/orchestration/home/project-request",
            body: HomeProjectRequestBodyDTO(
                content: input.content,
                targetProjectId: cleanTargetProjectId,
                projectName: cleanProjectName,
                targetEpoch: Self.trimmedNonEmpty(input.targetEpoch),
                homeMessageId: Self.trimmedNonEmpty(input.homeMessageId),
                requestId: Self.trimmedNonEmpty(input.requestId),
                whenBusy: Self.trimmedNonEmpty(input.whenBusy),
                materialRef: input.materialRef
            ),
            bearerToken: token
        )
        return try Self.decodeHomeProjectRequestResult(dto)
    }

    public func confirmHomeProjectRequest(
        bindingId: String,
        input: ConfirmHomeProjectRequestInput
    ) async throws -> HomeProjectRequestResult {
        let (profile, token) = try await activeContext()
        if profile.scope == .readonly {
            throw DomainError.serverRefused(code: "mobile_readonly", message: "보기 전용으로 연결된 기기에서는 요청을 확정할 수 없습니다.")
        }
        let cleanBinding = bindingId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanBinding.isEmpty,
              cleanBinding != ".",
              !cleanBinding.contains("/"),
              !cleanBinding.contains("\\"),
              !cleanBinding.contains(".."),
              !cleanBinding.contains(where: { $0.isWhitespace || $0 == "\0" }) else {
            throw DomainError.invalidInput("잘못된 bindingId입니다.")
        }
        let encodedBinding = try encodedSegment(cleanBinding, field: "bindingId")
        let targetProjectId = input.targetProjectId.trimmingCharacters(in: .whitespacesAndNewlines)
        let targetEpoch = input.targetEpoch.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !input.content.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw DomainError.invalidInput("메시지를 입력하세요.")
        }
        guard !targetProjectId.isEmpty, !targetEpoch.isEmpty else {
            throw DomainError.invalidInput("대상 프로젝트 정보가 비어 있습니다.")
        }
        let dto: HomeProjectRequestResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/orchestration/home/project-request/\(encodedBinding)/confirm",
            body: ConfirmHomeProjectRequestBodyDTO(
                content: input.content,
                targetProjectId: targetProjectId,
                targetEpoch: targetEpoch
            ),
            bearerToken: token
        )
        return try Self.decodeHomeProjectRequestResult(dto)
    }

    private static func trimmedNonEmpty(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else {
            return nil
        }
        return trimmed
    }

    private static func decodeHomeProjectRequestResult(_ dto: HomeProjectRequestResponseDTO) throws -> HomeProjectRequestResult {
        let kind = dto.kind?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        switch kind {
        case "ambiguous_project_target":
            guard let bindingId = Self.trimmedNonEmpty(dto.bindingId) else {
                throw DomainError.serverRefused(code: "invalid_response", message: "확인 식별자가 비어 있습니다.")
            }
            let candidates = try (dto.candidates ?? []).map { candidate -> HomeProjectCandidate in
                let projectId = Self.trimmedNonEmpty(candidate.projectId) ?? ""
                let projectName = Self.trimmedNonEmpty(candidate.projectName) ?? Self.trimmedNonEmpty(candidate.name) ?? ""
                let targetEpoch = Self.trimmedNonEmpty(candidate.targetEpoch) ?? ""
                guard !projectId.isEmpty, !projectName.isEmpty, !targetEpoch.isEmpty else {
                    throw DomainError.serverRefused(code: "invalid_response", message: "후보 프로젝트 정보가 올바르지 않습니다.")
                }
                return HomeProjectCandidate(projectId: projectId, projectName: projectName, targetEpoch: targetEpoch)
            }
            return .ambiguous(
                bindingId: bindingId,
                homeMessageId: Self.trimmedNonEmpty(dto.homeMessageId) ?? "",
                reason: Self.trimmedNonEmpty(dto.reason) ?? "no_match",
                candidates: candidates,
                wakes: dto.wakes ?? 0
            )
        case "delivered":
            guard let projectId = dto.projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !projectId.isEmpty,
                  let sessionId = dto.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines), !sessionId.isEmpty else {
                throw DomainError.serverRefused(code: "invalid_response", message: "전달 응답에 프로젝트 또는 세션 ID가 없습니다.")
            }
            return .delivered(
                bindingId: dto.bindingId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
                homeMessageId: dto.homeMessageId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "",
                projectId: projectId,
                sessionId: sessionId
            )
        default:
            throw DomainError.serverRefused(code: "invalid_response", message: "알 수 없는 응답 형식입니다 (\(kind)).")
        }
    }

    public func fetchEstopState() async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/bots/status",
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 0, reason: dto.reason, updatedAt: Date())
    }

    public func engageEstop(reason: String) async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/estop",
            body: EstopEngageRequestDTO(active: true, reason: reason),
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 0, reason: dto.reason, updatedAt: Date())
    }

    public func requestReleaseChallenge() async throws -> BiometricChallenge {
        let (profile, token) = try await activeContext()
        let dto: BiometricChallengeResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/estop/release-challenge",
            body: EmptyBody(),
            bearerToken: token
        )
        return BiometricChallenge(id: dto.biometricChallengeId, signingPayload: dto.signingPayload)
    }

    public func releaseEstop(challengeId: String, biometricSignature: String) async throws -> EstopState {
        let (profile, token) = try await activeContext()
        let dto: EstopResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/bots/estop",
            body: EstopReleaseRequestDTO(
                active: false,
                reason: "모바일에서 생체 인증으로 해제",
                biometricChallengeId: challengeId,
                biometricSignature: biometricSignature
            ),
            bearerToken: token
        )
        return EstopState(active: dto.isEstopActive, estopEpoch: dto.estopEpoch ?? 0, reason: dto.reason, updatedAt: Date())
    }
}

public extension Container {
    var apiClient: Factory<AgentFlowAPIClient> {
        self { AgentFlowAPIClient() }.singleton
    }

    var tokenStore: Factory<any SecureTokenStore> {
        self { KeychainTokenStore() }.singleton
    }

    var tailscaleMonitor: Factory<TailscaleNetworkMonitor> {
        self { TailscaleNetworkMonitor() }.singleton
    }

    var biometricAuthenticator: Factory<any BiometricAuthenticator> {
        self { LocalBiometricAuthenticator() }.singleton
    }

    var biometricSigner: Factory<any BiometricSigner> {
        self { SecureEnclaveBiometricSigner() }.singleton
    }

    var remoteProfileStore: Factory<RemoteProfileStore> {
        self {
            RemoteProfileStore(
                tokenStore: self.tokenStore(),
                apiClient: self.apiClient(),
                vpnMonitor: self.tailscaleMonitor()
            )
        }.singleton
    }

    var connectionRepository: Factory<any ConnectionRepository> {
        self { self.remoteProfileStore() }.singleton
    }

    var genUiSubmissionAuthority: Factory<GenUiSubmissionAuthority> {
        self { GenUiSubmissionAuthority(archive: GenUiHoldArchive()) }.singleton
    }

    var genUiCardClient: Factory<any GenUiCardClient> {
        self { LiveGenUiCardClient(apiClient: self.apiClient(), profileStore: self.remoteProfileStore()) }.singleton
    }

    var liveRepository: Factory<LiveAgentFlowRepository> {
        self {
            LiveAgentFlowRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore(),
                signer: self.biometricSigner(),
                genUiAuthority: self.genUiSubmissionAuthority(),
                realtimeClient: self.deskRealtimeClient()
            )
        }.singleton
    }

    var botRepository: Factory<any BotRepository> {
        self { self.liveRepository() }.singleton
    }

    var inboxRepository: Factory<any InboxRepository> {
        self { self.liveRepository() }.singleton
    }

    var projectRepository: Factory<any ProjectRepository> {
        self { self.liveRepository() }.singleton
    }

    var estopRepository: Factory<any EstopRepository> {
        self { self.liveRepository() }.singleton
    }

    var surfaceRepository: Factory<LiveSurfaceRepository> {
        self {
            LiveSurfaceRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore(),
                approvals: self.liveRepository()
            )
        }.singleton
    }

    var boardRepository: Factory<any BoardRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var notificationRepository: Factory<any NotificationRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var usageRepository: Factory<any UsageRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var incidentRepository: Factory<any IncidentRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var evidenceRepository: Factory<any EvidenceRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var deviceRepository: Factory<any DeviceRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var pushRegistrationRepository: Factory<any PushRegistrationRepository> {
        self { self.surfaceRepository() }.singleton
    }

    var hostModeRepository: Factory<any HostModeRepository> {
        self {
            LiveHostModeRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore()
            )
        }.singleton
    }

    var qaRepository: Factory<any QaRepository> {
        self {
            LiveQaRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore()
            )
        }.singleton
    }

    var agUiStreamClient: Factory<any AgUiStreamingClient> {
        self { URLSessionAgUiStreamClient() }.singleton
    }

    var deskRealtimeClient: Factory<LiveDeskRoomRealtimeClient> {
        self {
            LiveDeskRoomRealtimeClient(
                profileStore: self.remoteProfileStore(),
                connectionIdStore: self.apiClient().connectionIdStore
            )
        }.singleton
    }

    var roomRealtimeClient: Factory<any RoomRealtimeClient> {
        self { self.deskRealtimeClient() }.singleton
    }

    var deskProgressStreamClient: Factory<any DeskProgressStreamingClient> {
        self { self.deskRealtimeClient() }.singleton
    }

    var accountFailoverRepository: Factory<any AccountFailoverRepository> {
        self {
            LiveAccountFailoverRepository(
                apiClient: self.apiClient(),
                profileStore: self.remoteProfileStore()
            )
        }.singleton
    }
}

private struct RoomReplyEnvelope: Decodable, Sendable {
    let chainId: String
    let replyProgress: RoomReplyProgress?
}
