import AgentFlowDomain
import CryptoKit
import Foundation

/// Read models for the board, notification inbox, usage, incidents, evidence and device list.
/// Every call goes to an existing Desk server route; nothing is cached or computed locally.
public final class LiveSurfaceRepository: BoardRepository, NotificationRepository, UsageRepository,
    IncidentRepository, EvidenceRepository, DeviceRepository, PushRegistrationRepository, Sendable {
    private let apiClient: AgentFlowAPIClient
    private let profileStore: RemoteProfileStore
    private let approvals: any InboxRepository
    private let imageGate: BoundedConcurrencyGate

    public init(
        apiClient: AgentFlowAPIClient,
        profileStore: RemoteProfileStore,
        approvals: any InboxRepository,
        imageGate: BoundedConcurrencyGate = BoundedConcurrencyGate()
    ) {
        self.apiClient = apiClient
        self.profileStore = profileStore
        self.approvals = approvals
        self.imageGate = imageGate
    }

    private func fetchPinnedPendingApprovalsWithWarning(in context: HostRequestContext) async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?) {
        if let live = approvals as? LiveAgentFlowRepository {
            return try await live.fetchPendingApprovalsWithWarning(in: context)
        }
        let result = try await approvals.fetchPendingApprovalsWithWarning()
        try await profileStore.verifyContextActive(context)
        return result
    }

    public func fetchBoard() async throws -> BoardSnapshot {
        try await profileStore.executeIsolated { context in
            let state: AfStateDTO = try await apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/af/state",
                bearerToken: context.token
            )
            try await profileStore.verifyContextActive(context)
            let pending = try await fetchPinnedPendingApprovalsWithWarning(in: context)
            let snapshot = SurfaceMapper.board(state: state, approvals: pending.approvals)
            return BoardSnapshot(
                cards: snapshot.cards,
                pullRequests: snapshot.pullRequests,
                holdActive: snapshot.holdActive,
                toolApprovalsWarning: pending.toolApprovalsWarning
            )
        }
    }

    public func fetchNotifications() async throws -> [NotificationItem] {
        try await profileStore.executeIsolated { context in
            let items: [InboxItemDTO] = try await apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/inbox",
                queryItems: [URLQueryItem(name: "status", value: "open")],
                bearerToken: context.token
            )
            return items.map(SurfaceMapper.notification)
        }
    }

    public func dismissNotifications(ids: [String]) async throws -> InboxDismissResult {
        try await profileStore.executeIsolated { context in
            guard context.profile.scope != .readonly else {
                throw DomainError.serverRefused(
                    code: "mobile_readonly",
                    message: "보기 전용으로 연결된 기기에서는 알림을 치울 수 없습니다."
                )
            }
            let response: DismissInboxResponseDTO = try await apiClient.post(
                baseURL: context.profile.baseURL,
                path: "/api/inbox/dismiss",
                body: DismissInboxRequestDTO(ids: ids),
                bearerToken: context.token
            )
            return InboxDismissResult(
                updated: response.updated ?? 0,
                skippedAfIds: response.skippedAfIds ?? []
            )
        }
    }

    public func resolveNotification(id: String) async throws {
        struct ResolveBody: Encodable, Sendable {
            let status: String
        }
        let context = try await profileStore.activeRequestContext()
        guard context.profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 알림을 해결 처리할 수 없습니다."
            )
        }
        guard let encodedId = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("유효한 알림 식별자가 아닙니다.")
        }
        try await profileStore.executeIsolated(context: context) { pinned in
            let _: ResolveInboxResponseDTO = try await apiClient.post(
                baseURL: pinned.profile.baseURL,
                path: "/api/inbox/\(encodedId)/resolve",
                body: ResolveBody(status: "resolved"),
                bearerToken: pinned.token
            )
        }
    }

    public func retryNotification(id: String) async throws {
        let context = try await profileStore.activeRequestContext()
        guard context.profile.scope == .standard else {
            throw DomainError.serverRefused(
                code: "mobile_readonly",
                message: "보기 전용으로 연결된 기기에서는 알림을 다시 시도할 수 없습니다."
            )
        }
        guard let encodedId = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("유효한 알림 식별자가 아닙니다.")
        }
        try await profileStore.executeIsolated(context: context) { pinned in
            let _: ResolveInboxResponseDTO = try await apiClient.post(
                baseURL: pinned.profile.baseURL,
                path: "/api/inbox/\(encodedId)/retry",
                body: EmptyBody(),
                bearerToken: pinned.token
            )
        }
    }

    private static func dayString(from date: Date, calendar: Calendar) -> String {
        let components = calendar.dateComponents([.year, .month, .day], from: date)
        return String(
            format: "%04d-%02d-%02d",
            components.year ?? 1970,
            components.month ?? 1,
            components.day ?? 1
        )
    }

    public func fetchUsage(now: Date) async throws -> UsageOverview {
        try await profileStore.executeIsolated { context in
            var calendar = Calendar(identifier: .gregorian)
            calendar.timeZone = .current
            let from = calendar.date(byAdding: .day, value: -61, to: now) ?? now
            let fromString = Self.dayString(from: from, calendar: calendar)
            let toString = Self.dayString(from: now, calendar: calendar)
            async let reportTask: UsageReportDTO = apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/usage/report",
                queryItems: [
                    URLQueryItem(name: "from", value: fromString),
                    URLQueryItem(name: "to", value: toString),
                    URLQueryItem(name: "tzOffsetMinutes", value: String(calendar.timeZone.secondsFromGMT(for: now) / 60))
                ],
                bearerToken: context.token
            )
            async let limitsTask: UsageLimitsDTO = apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/usage/limits",
                bearerToken: context.token
            )
            async let budgetsTask: UsageBudgetsDTO = apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/usage/budgets",
                bearerToken: context.token
            )
            async let snapshotTask: SnapshotResponseDTO = apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: context.token
            )
            let report = try await reportTask
            let limits = try await limitsTask
            let budgets = try await budgetsTask
            let snapshot = try await snapshotTask
            try await profileStore.verifyContextActive(context)
            let names = Dictionary(uniqueKeysWithValues: (snapshot.projects ?? []).map { ($0.id, $0.name) })
            return SurfaceMapper.usage(report: report, limits: limits, budgets: budgets, projectNames: names)
        }
    }

    public func fetchIncidents() async throws -> IncidentOverview {
        try await profileStore.executeIsolated { context in
            let dto: IncidentsOverviewDTO = try await apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/af/incidents",
                bearerToken: context.token
            )
            return SurfaceMapper.incidents(dto)
        }
    }

    public func fetchEvidence(
        project: String,
        run: String,
        state: CardState,
        title: String,
        pullRequests: [RunPullRequest]
    ) async throws -> RunEvidence {
        try await profileStore.executeIsolated { context in
            let afState: AfStateDTO = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/af/state", bearerToken: context.token)
            try await profileStore.verifyContextActive(context)
            let allRuns = (afState.projects ?? []).flatMap { $0.runs ?? [] } + (afState.runs ?? [])
            let current = allRuns.first { $0.run == run }
            let actions = RunActionMapper.map(current?.actions ?? [])

            var diffFiles: [DiffFile] = []
            var diffUnavailableReason: String?
            var riskBriefing: DiffRiskBriefing?
            let snapshot: SnapshotSessionsDTO = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/snapshot", bearerToken: context.token)
            try await profileStore.verifyContextActive(context)
            let sessionId = snapshot.sessions?.first(where: { $0.afRun == run })?.id
            if let sessionId, let encoded = RemoteHostProfile.encodePathSegment(sessionId) {
                do {
                    let diff: SessionDiffResponseDTO = try await apiClient.post(
                        baseURL: context.profile.baseURL,
                        path: "/api/sessions/\(encoded)/diff",
                        body: SessionDiffScopeRequestDTO(kind: "session"),
                        bearerToken: context.token
                    )
                    try await profileStore.verifyContextActive(context)
                    diffFiles = DtoMapper.mapDiffFiles(diff)
                    riskBriefing = ServerMetaMapper.riskBriefing(diff.riskBriefing)
                } catch {
                    try Task.checkCancellation()
                    try await profileStore.verifyContextActive(context)
                    diffUnavailableReason = try Self.diffFailureReason(error)
                }
            } else {
                diffUnavailableReason = "이 작업에 연결된 대화를 찾지 못해 변경 내용을 불러오지 못했어요."
            }

            var visual: [VisualEvidenceItem] = []
            let qa: QaEvidenceListDTO = try await apiClient.get(
                baseURL: context.profile.baseURL,
                path: "/api/qa-evidence",
                queryItems: [URLQueryItem(name: "runId", value: run)],
                bearerToken: context.token
            )
            for record in qa.records {
                for artifact in record.artifacts where artifact.mimeType.hasPrefix("image/") {
                    visual.append(
                        VisualEvidenceItem(
                            id: artifact.artifactId,
                            kind: artifact.kind,
                            mimeType: artifact.mimeType,
                            sha256: artifact.sha256,
                            capturedAt: artifact.capturedAt,
                            evidenceId: record.evidenceId
                        )
                    )
                }
            }

            return RunEvidence(
                runId: run,
                projectId: project,
                title: title,
                cardState: current.map { CardState(rawValue: $0.cardState.uppercased()) ?? .idle } ?? state,
                diffFiles: diffFiles,
                visualItems: visual,
                pullRequest: pullRequests.first { $0.run == run },
                actions: actions,
                sessionId: sessionId,
                diffUnavailableReason: diffUnavailableReason,
                riskBriefing: riskBriefing
            )
        }
    }

    private static func diffFailureReason(_ error: Error) throws -> String? {
        switch error {
        case DomainError.serverRefused("session_file_evidence_unavailable", _):
            return nil
        case DomainError.serverRefused(let code, _)
            where ["unauthorized", "sign_in_required", "token_revoked", "forbidden_origin"].contains(code):
            throw error
        case let refusal as DomainError:
            switch refusal {
            case .serverRefused, .networkFailure, .transportFailure:
                return refusal.userFacingMessageKo
            default:
                throw error
            }
        case let denied as SessionAccessDeniedError:
            return denied.errorDescription
        default:
            throw error
        }
    }

    public func performAction(
        project: String, run: String, action: RunAction, answer: RunActionAnswer
    ) async throws -> ActionResult {
        try await RunActionClient(api: apiClient, profiles: profileStore)
            .perform(project: project, run: run, action: action, answer: answer)
    }

    public func fetchDevices() async throws -> DeviceDirectory {
        try await profileStore.executeIsolated { context in
            let dto: MobileDevicesDTO = try await apiClient.get(baseURL: context.profile.baseURL, path: "/api/mobile/devices", bearerToken: context.token)
            return DeviceDirectory(
                devices: dto.devices.map {
                    PairedDevice(id: $0.id, label: $0.label, lastSeenAt: $0.lastSeenAt?.date, isCurrent: $0.isCurrent, scope: $0.scope, biometricKeyRegistered: $0.biometricKeyRegistered, projectIds: $0.projectIds)
                },
                push: ServerPushStatus(apns: dto.push?.apns ?? false, fcm: dto.push?.fcm ?? false)
            )
        }
    }

    public func revokeCurrentDevice() async throws {
        try await profileStore.executeIsolated { context in
            try await apiClient.delete(baseURL: context.profile.baseURL, path: "/api/mobile/devices/current", bearerToken: context.token)
        }
    }

    public func registerBiometricKey(publicKey: String) async throws {
        try await profileStore.executeIsolated { context in
            let _: BiometricKeyResponseDTO = try await apiClient.post(
                baseURL: context.profile.baseURL,
                path: "/api/mobile/biometric-key",
                body: BiometricKeyRequestDTO(publicKey: publicKey),
                bearerToken: context.token
            )
        }
    }

    public func registerApnsToken(_ tokenHex: String, quietHours: QuietHoursSchedule? = nil) async throws {
        try await profileStore.executeIsolated { context in
            let response: PushTokenResponseDTO = try await apiClient.post(
                baseURL: context.profile.baseURL,
                path: "/api/mobile/push-token",
                body: PushTokenRequestDTO(platform: "apns", token: tokenHex, quietHours: quietHours),
                bearerToken: context.token
            )
            guard response.registered else {
                throw DomainError.networkFailure("호스트가 푸시 토큰을 등록하지 않았습니다.")
            }
        }
    }

    /// Loads one evidence image through the authenticated route. The bytes are shown only when
    /// their SHA-256 equals the hash the server recorded for the artifact.
    public func fetchEvidenceImage(_ item: VisualEvidenceItem) async throws -> Data {
        try await profileStore.executeIsolated { context in
            guard let encoded = RemoteHostProfile.encodePathSegment(item.evidenceId) else {
                throw DomainError.invalidInput("증거 ID가 올바르지 않습니다.")
            }
            let client = apiClient
            let store = profileStore
            let (data, response) = try await imageGate.withPermit {
                try await store.verifyContextActive(context)
                return try await client.getData(
                    baseURL: context.profile.baseURL,
                    path: "/api/qa-evidence/\(encoded)/image",
                    queryItems: [URLQueryItem(name: "artifactId", value: item.id)],
                    bearerToken: context.token,
                    accept: "image/*"
                )
            }
            let actual = SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined()
            let served = response.value(forHTTPHeaderField: "X-Content-SHA256")?.lowercased()
            guard actual == item.sha256.lowercased(), served == nil || served == actual else {
                throw DomainError.networkFailure("이미지 해시가 기록과 달라 표시하지 않습니다.")
            }
            return data
        }
    }
}
