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

    private func activeContext() async throws -> (profile: RemoteHostProfile, token: String?) {
        guard let profile = await profileStore.activeProfile() else {
            throw DomainError.noActiveProfile
        }
        return (profile, await profileStore.bearerToken(for: profile.id))
    }

    public func fetchBoard() async throws -> BoardSnapshot {
        let (profile, token) = try await activeContext()
        let state: AfStateDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/af/state", bearerToken: token)
        let pending = try await approvals.fetchPendingApprovals()
        return SurfaceMapper.board(state: state, approvals: pending)
    }

    public func fetchNotifications() async throws -> [NotificationItem] {
        let (profile, token) = try await activeContext()
        let items: [InboxItemDTO] = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/inbox",
            queryItems: [URLQueryItem(name: "status", value: "open")],
            bearerToken: token
        )
        return items.map(SurfaceMapper.notification)
    }

    public func fetchUsage(now: Date) async throws -> UsageOverview {
        let (profile, token) = try await activeContext()
        let formatter = DateFormatter()
        formatter.calendar = Calendar(identifier: .gregorian)
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = "yyyy-MM-dd"
        let from = Calendar(identifier: .gregorian).date(byAdding: .day, value: -29, to: now) ?? now
        let report: UsageReportDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/usage/report",
            queryItems: [
                URLQueryItem(name: "from", value: formatter.string(from: from)),
                URLQueryItem(name: "to", value: formatter.string(from: now))
            ],
            bearerToken: token
        )
        let limits: UsageLimitsDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/usage/limits", bearerToken: token)
        let budgets: UsageBudgetsDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/usage/budgets", bearerToken: token)
        let snapshot: SnapshotResponseDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/snapshot", bearerToken: token)
        let names = Dictionary(uniqueKeysWithValues: (snapshot.projects ?? []).map { ($0.id, $0.name) })
        return SurfaceMapper.usage(report: report, limits: limits, budgets: budgets, projectNames: names)
    }

    public func fetchIncidents() async throws -> IncidentOverview {
        let (profile, token) = try await activeContext()
        let dto: IncidentsOverviewDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/af/incidents/",
            bearerToken: token
        )
        return SurfaceMapper.incidents(dto)
    }

    public func fetchEvidence(
        project: String,
        run: String,
        state: CardState,
        title: String,
        pullRequests: [RunPullRequest]
    ) async throws -> RunEvidence {
        let (profile, token) = try await activeContext()
        let afState: AfStateDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/af/state", bearerToken: token)
        let allRuns = (afState.projects ?? []).flatMap { $0.runs ?? [] } + (afState.runs ?? [])
        let actions = SurfaceMapper.actions(from: allRuns.first { $0.run == run })

        var diffFiles: [DiffFile] = []
        let snapshot: SnapshotSessionsDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/snapshot", bearerToken: token)
        if let sessionId = snapshot.sessions?.first(where: { $0.afRun == run })?.id,
           let encoded = RemoteHostProfile.encodePathSegment(sessionId) {
            let diff: SessionDiffResponseDTO = try await apiClient.post(
                baseURL: profile.baseURL,
                path: "/api/sessions/\(encoded)/diff",
                body: SessionDiffScopeRequestDTO(kind: "session"),
                bearerToken: token
            )
            diffFiles = DtoMapper.mapDiffFiles(diff)
        }

        var visual: [VisualEvidenceItem] = []
        let qa: QaEvidenceListDTO = try await apiClient.get(
            baseURL: profile.baseURL,
            path: "/api/qa-evidence",
            queryItems: [URLQueryItem(name: "runId", value: run)],
            bearerToken: token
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
            cardState: state,
            diffFiles: diffFiles,
            visualItems: visual,
            pullRequest: pullRequests.first { $0.run == run },
            actions: actions
        )
    }

    public func performAction(project: String, run: String, action: RunAction) async throws -> ActionResult {
        let (profile, token) = try await activeContext()
        let result: AfOperationResultDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/af/act",
            body: AfActRequestDTO(project: project, run: run, op: action.op, index: action.index),
            bearerToken: token
        )
        return ActionResult(exitCode: result.code, stderr: result.stderr ?? "")
    }

    public func fetchDevices() async throws -> DeviceDirectory {
        let (profile, token) = try await activeContext()
        let dto: MobileDevicesDTO = try await apiClient.get(baseURL: profile.baseURL, path: "/api/mobile/devices", bearerToken: token)
        return DeviceDirectory(
            devices: dto.devices.map {
                PairedDevice(id: $0.id, label: $0.label, lastSeenAt: $0.lastSeenAt?.date, isCurrent: $0.isCurrent, scope: $0.scope, biometricKeyRegistered: $0.biometricKeyRegistered)
            },
            push: ServerPushStatus(apns: dto.push?.apns ?? false, fcm: dto.push?.fcm ?? false)
        )
    }

    public func revokeCurrentDevice() async throws {
        let (profile, token) = try await activeContext()
        try await apiClient.delete(baseURL: profile.baseURL, path: "/api/mobile/devices/current", bearerToken: token)
    }

    public func registerBiometricKey(publicKey: String) async throws {
        let (profile, token) = try await activeContext()
        let _: BiometricKeyResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/mobile/biometric-key",
            body: BiometricKeyRequestDTO(publicKey: publicKey),
            bearerToken: token
        )
    }

    public func registerApnsToken(_ tokenHex: String) async throws {
        let (profile, token) = try await activeContext()
        let response: PushTokenResponseDTO = try await apiClient.post(
            baseURL: profile.baseURL,
            path: "/api/mobile/push-token",
            body: PushTokenRequestDTO(platform: "apns", token: tokenHex),
            bearerToken: token
        )
        guard response.registered else {
            throw DomainError.networkFailure("호스트가 푸시 토큰을 등록하지 않았습니다.")
        }
    }

    /// Loads one evidence image through the authenticated route. The bytes are shown only when
    /// their SHA-256 equals the hash the server recorded for the artifact.
    public func fetchEvidenceImage(_ item: VisualEvidenceItem) async throws -> Data {
        let (profile, token) = try await activeContext()
        guard let encoded = RemoteHostProfile.encodePathSegment(item.evidenceId) else {
            throw DomainError.invalidInput("증거 ID가 올바르지 않습니다.")
        }
        let client = apiClient
        let (data, response) = try await imageGate.withPermit {
            try await client.getData(
                baseURL: profile.baseURL,
                path: "/api/qa-evidence/\(encoded)/image",
                queryItems: [URLQueryItem(name: "artifactId", value: item.id)],
                bearerToken: token,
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
