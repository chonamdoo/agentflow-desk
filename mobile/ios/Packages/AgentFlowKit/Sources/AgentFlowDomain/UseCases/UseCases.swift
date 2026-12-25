import Foundation

public struct LoadPendingApprovalsUseCase: Sendable {
    private let repository: any InboxRepository

    public init(repository: any InboxRepository) {
        self.repository = repository
    }

    public func execute() async throws -> [ApprovalRequest] {
        let items = try await repository.fetchPendingApprovals()
        return ApprovalRequest.sortNarrowFirst(items)
    }

    public func executeWithWarning() async throws -> (approvals: [ApprovalRequest], toolApprovalsWarning: String?) {
        let result = try await repository.fetchPendingApprovalsWithWarning()
        return (ApprovalRequest.sortNarrowFirst(result.approvals), result.toolApprovalsWarning)
    }
}

public struct ResolveApprovalUseCase: Sendable {
    private let repository: any InboxRepository
    private let biometrics: any BiometricAuthenticator
    private let now: @Sendable () -> Date

    public init(
        repository: any InboxRepository,
        biometrics: any BiometricAuthenticator,
        now: @escaping @Sendable () -> Date = { Date() }
    ) {
        self.repository = repository
        self.biometrics = biometrics
        self.now = now
    }

    public func execute(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        denialReason: String? = nil
    ) async throws -> ApprovalOutcome {
        if approval.isExpired(at: now()) {
            throw DomainError.approvalExpired(approval.id)
        }

        var biometricAttested = false
        // A bot approve of a financial/destructive action is proven by the hardware-key signature the
        // repository collects after the server's challenge; every other decision keeps a Face ID check.
        let signedByKey = approval.source == .botApproval && decision != .deny && approval.requiresBiometric
        let requiresBiometricVerification = !signedByKey
            && (approval.source == .botApproval || (decision != .deny && approval.requiresBiometric))
        if requiresBiometricVerification {
            let authResult = await biometrics.authenticate(
                reason: approval.biometricReason(for: decision)
            )
            switch authResult {
            case .success:
                biometricAttested = true
            case .failure(let error):
                throw error
            }
        }

        return try await repository.submitApprovalDecision(
            approval: approval,
            decision: decision,
            biometricAttested: biometricAttested,
            denialReason: denialReason
        )
    }
}

public struct PairRemoteHostUseCase: Sendable {
    private let repository: any ConnectionRepository
    private let now: @Sendable () -> Date

    public init(repository: any ConnectionRepository, now: @escaping @Sendable () -> Date = { Date() }) {
        self.repository = repository
        self.now = now
    }

    public func prepareConfirmation(rawURI: String) async throws -> PendingPairingConfirmation {
        let trimmed = rawURI.trimmingCharacters(in: .whitespacesAndNewlines)
        let payload = try PairingUriParser.parse(trimmed)
        let profiles = await repository.loadProfiles()
        let canonicalId = payload.canonicalProfileId
        let existing = profiles.first {
            $0.id == canonicalId || RemoteHostProfile.canonicalProfileId(for: $0.baseURL) == canonicalId
        }
        return PendingPairingConfirmation(rawURI: trimmed, payload: payload, existingProfile: existing)
    }

    /// Exchange-code failures are thrown as `PairingError`, which records whether the code may be spent.
    public func execute(
        rawURI: String,
        deviceLabel: String,
        biometricPublicKey: String? = nil,
        shouldCommit: @escaping @Sendable () async -> Bool = { true }
    ) async throws -> RemoteHostProfile {
        let payload = try PairingUriParser.parse(rawURI)
        let label = deviceLabel.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !label.isEmpty else {
            throw DomainError.invalidInput("Device label is required.")
        }

        if let token = payload.bearerToken, payload.pairingCode == nil {
            let profile = RemoteHostProfile(
                id: payload.canonicalProfileId,
                label: payload.primaryURL.host ?? "AgentFlow Desk",
                baseURL: payload.primaryURL,
                tailscaleHost: payload.tailscaleHost,
                lanHost: payload.lanHost,
                environmentId: payload.environmentId,
                scope: payload.scope,
                agUiStreamTemplate: payload.agUiStreamTemplate,
                lastVerifiedVersion: payload.version
            )
            guard await shouldCommit() else {
                throw CancellationError()
            }
            try await repository.saveProfile(profile, bearerToken: token)
            return try await repository.selectProfile(id: profile.id)
        }

        guard !payload.isExpired(at: now()) else {
            throw PairingError(reason: .ticketExpired, exchangeSent: false)
        }
        let environmentId = try await resolveEnvironmentId(for: payload)
        let exchanged: (profile: RemoteHostProfile, bearerToken: String)
        do {
            exchanged = try await repository.exchangePairing(
                payload: payload,
                environmentId: environmentId,
                deviceLabel: label,
                biometricPublicKey: biometricPublicKey
            )
        } catch {
            throw PairingError.classify(error, phase: .exchange)
        }
        guard await shouldCommit() else {
            throw CancellationError()
        }
        do {
            try await repository.saveProfile(exchanged.profile, bearerToken: exchanged.bearerToken)
            return try await repository.selectProfile(id: exchanged.profile.id)
        } catch {
            throw PairingError(reason: .other(error.localizedDescription), exchangeSent: true)
        }
    }

    private func resolveEnvironmentId(for payload: PairingPayload) async throws -> String {
        let qrEnvironment = payload.environmentId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let probed: String
        do {
            probed = try await repository.fetchHostEnvironment(baseURL: payload.primaryURL)
                .environmentId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        } catch {
            throw PairingError.classify(error, phase: .environmentProbe)
        }
        if !qrEnvironment.isEmpty {
            if !probed.isEmpty, probed != qrEnvironment {
                throw PairingError(reason: .environmentMismatch, exchangeSent: false)
            }
            return qrEnvironment
        }
        guard !probed.isEmpty else {
            throw PairingError(
                reason: .other("Mac이 환경 ID를 알려 주지 않아 연결할 수 없어요."),
                exchangeSent: false
            )
        }
        return probed
    }
}

public struct GlobalHaltUseCase: Sendable {
    private let repository: any EstopRepository
    private let signer: any BiometricSigner

    public init(
        repository: any EstopRepository,
        signer: any BiometricSigner
    ) {
        self.repository = repository
        self.signer = signer
    }

    public func engage(reason: String) async throws -> EstopState {
        let cleaned = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalReason = cleaned.isEmpty ? "모바일에서 전체 봇 멈춤" : cleaned
        return try await repository.engageEstop(reason: finalReason)
    }

    /// Challenge from the server, then the biometric prompt signs it, then the release carries the
    /// signature. A refused challenge never reaches the prompt; a cancelled prompt sends nothing.
    public func release() async throws -> EstopState {
        let challenge = try await repository.requestReleaseChallenge()
        switch await signer.sign(payload: challenge.signingPayload, reason: "전체 봇 멈춤을 해제합니다") {
        case .success(let signature):
            return try await repository.releaseEstop(challengeId: challenge.id, biometricSignature: signature)
        case .failure(let error):
            throw error
        }
    }
}

/// Validates and creates a multi-bot group room with at least two unique member bots.
public struct CreateRoomUseCase: Sendable {
    private let repository: any BotRepository

    public init(repository: any BotRepository) {
        self.repository = repository
    }

    public func execute(
        name: String,
        mode: String = RoomMode.coordinator.rawValue,
        botIds: [String],
        maxHops: Int? = nil,
        coordinatorBotId: String? = nil,
        starterPrompt: String? = nil
    ) async throws -> RoomSummary {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else {
            throw DomainError.invalidInput("그룹 대화 이름을 입력해 주세요.")
        }
        var seen = Set<String>()
        let uniqueBots = botIds
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty && seen.insert($0).inserted }
        guard uniqueBots.count >= 2 else {
            throw DomainError.invalidInput("그룹 대화에는 봇을 2명 이상 선택해야 합니다.")
        }
        let cleanedPrompt = starterPrompt?.trimmingCharacters(in: .whitespacesAndNewlines)
        let effectivePrompt = (cleanedPrompt?.isEmpty == false) ? cleanedPrompt : nil
        return try await repository.createRoom(
            name: trimmedName,
            mode: mode,
            botIds: uniqueBots,
            maxHops: maxHops,
            coordinatorBotId: coordinatorBotId ?? uniqueBots.first,
            starterPrompt: effectivePrompt
        )
    }
}

/// Deletes an installed bot after explicit user confirmation.
public struct DeleteBotUseCase: Sendable {
    private let repository: any BotRepository

    public init(repository: any BotRepository) {
        self.repository = repository
    }

    public func execute(botId: String) async throws {
        let trimmed = botId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            throw DomainError.invalidInput("삭제할 봇을 찾을 수 없습니다.")
        }
        try await repository.deleteBot(botId: trimmed)
    }
}
