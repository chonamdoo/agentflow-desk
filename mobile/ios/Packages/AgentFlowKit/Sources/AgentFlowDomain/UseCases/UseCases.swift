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
        let requiresBiometricVerification = approval.source == .botApproval
            || (decision != .deny && approval.requiresBiometric)
        if requiresBiometricVerification {
            let authResult = await biometrics.authenticate(
                reason: "\(approval.authorityTool) → \(approval.authorityTarget) 승인"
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

    public init(repository: any ConnectionRepository) {
        self.repository = repository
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

    public func execute(rawURI: String, deviceLabel: String) async throws -> RemoteHostProfile {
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
            try await repository.saveProfile(profile, bearerToken: token)
            return try await repository.selectProfile(id: profile.id)
        }

        let exchanged = try await repository.exchangePairing(payload: payload, deviceLabel: label)
        try await repository.saveProfile(exchanged.profile, bearerToken: exchanged.bearerToken)
        return try await repository.selectProfile(id: exchanged.profile.id)
    }
}

public struct GlobalHaltUseCase: Sendable {
    private let repository: any EstopRepository
    private let biometrics: any BiometricAuthenticator

    public init(
        repository: any EstopRepository,
        biometrics: any BiometricAuthenticator
    ) {
        self.repository = repository
        self.biometrics = biometrics
    }

    public func engage(reason: String) async throws -> EstopState {
        let cleaned = reason.trimmingCharacters(in: .whitespacesAndNewlines)
        let finalReason = cleaned.isEmpty ? "모바일에서 전체 정지" : cleaned
        return try await repository.engageEstop(reason: finalReason)
    }

    public func release() async throws -> EstopState {
        let authResult = await biometrics.authenticate(reason: "전체 정지를 해제합니다")
        switch authResult {
        case .success:
            return try await repository.releaseEstop()
        case .failure(let error):
            throw error
        }
    }
}
