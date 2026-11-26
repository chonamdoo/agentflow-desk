import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

private final class StubBiometrics: BiometricAuthenticator, @unchecked Sendable {
    private let result: Result<Void, DomainError>
    private(set) var callCount = 0

    init(result: Result<Void, DomainError>) {
        self.result = result
    }

    func authenticate(reason: String) async -> Result<Void, DomainError> {
        callCount += 1
        return result
    }
}

private final class StubInboxRepository: InboxRepository, @unchecked Sendable {
    var items: [ApprovalRequest] = []
    private(set) var lastSubmittedBiometric: Bool?

    func fetchPendingApprovals() async throws -> [ApprovalRequest] {
        items
    }

    func submitApprovalDecision(
        approval: ApprovalRequest,
        decision: ApprovalResolution,
        biometricAttested: Bool,
        denialReason: String?
    ) async throws -> ApprovalOutcome {
        lastSubmittedBiometric = biometricAttested
        return ApprovalOutcome(
            approvalId: approval.id,
            decision: decision,
            acceptedByServer: true,
            message: "Accepted"
        )
    }
}

private final class StubEstopRepository: EstopRepository, @unchecked Sendable {
    var current = EstopState.inactive

    func fetchEstopState() async throws -> EstopState { current }

    func engageEstop(reason: String) async throws -> EstopState {
        current = EstopState(active: true, estopEpoch: current.estopEpoch + 1, reason: reason)
        return current
    }

    func releaseEstop() async throws -> EstopState {
        current = EstopState(active: false, estopEpoch: current.estopEpoch + 1, reason: nil)
        return current
    }
}

private actor StubConnectionRepository: ConnectionRepository {
    private var profiles: [RemoteHostProfile] = []
    private var selected: String?
    private(set) var savedTokens: [String: String] = [:]

    func loadProfiles() async -> [RemoteHostProfile] { profiles }
    func activeProfile() async -> RemoteHostProfile? { profiles.first(where: { $0.id == selected }) }

    func saveProfile(_ profile: RemoteHostProfile, bearerToken: String?) async throws {
        if let idx = profiles.firstIndex(where: { $0.id == profile.id }) {
            profiles[idx] = profile
        } else {
            profiles.append(profile)
        }
        if let bearerToken {
            savedTokens[profile.id] = bearerToken
        }
    }

    func selectProfile(id: String) async throws -> RemoteHostProfile {
        selected = id
        guard let profile = profiles.first(where: { $0.id == id }) else {
            throw DomainError.noActiveProfile
        }
        return profile
    }

    func deleteProfile(id: String) async throws {
        profiles.removeAll { $0.id == id }
    }

    func checkHealth(profile: RemoteHostProfile) async throws -> ServerHealth {
        ServerHealth(ok: true, name: "codeden", version: "0.7.10", uptimeSec: 42)
    }

    func exchangePairing(
        payload: PairingPayload,
        deviceLabel: String
    ) async throws -> (profile: RemoteHostProfile, bearerToken: String) {
        let profile = RemoteHostProfile(
            id: payload.canonicalProfileId,
            label: payload.primaryURL.host ?? "Desk",
            baseURL: payload.primaryURL,
            environmentId: payload.environmentId,
            scope: payload.scope
        )
        return (profile, "cds_exchanged_token")
    }

    func currentVpnStatus() async -> VpnInterfaceStatus {
        VpnInterfaceStatus(isConnected: true, hasUtunInterface: true, tailscaleIPv4: "100.72.1.5", interfaceNames: ["utun4"])
    }
}

final class DomainUseCasesTests: XCTestCase {
    func testCardStateExitCodeAndMobileCapabilitiesInvariants() {
        XCTAssertEqual(CardState.allCases.count, 11)
        XCTAssertEqual(AfExitCode.refused.tone, .refusal)
        XCTAssertEqual(AfExitCode.busy.tone, .refusal)
        XCTAssertEqual(AfExitCode.error.tone, .failed)
        XCTAssertNotEqual(AfExitCode.refused.tone, AfExitCode.error.tone)

        XCTAssertTrue(MobileCapabilityAction.sendApproval.isAllowed(biometricVerified: false))
        XCTAssertFalse(MobileCapabilityAction.financialApproval.isAllowed(biometricVerified: false))
        XCTAssertTrue(MobileCapabilityAction.financialApproval.isAllowed(biometricVerified: true))
        XCTAssertFalse(MobileCapabilityAction.editGuards.isAllowed(biometricVerified: true))
        XCTAssertFalse(MobileCapabilityAction.readVaultPlaintext.isAllowed(biometricVerified: true))
        XCTAssertFalse(MobileCapabilityAction.rawBackup.isAllowed(biometricVerified: true))
        XCTAssertFalse(MobileCapabilityAction.voiceApproval.isAllowed(biometricVerified: true))
    }

    func testResolveApprovalEnforcesBiometricForBotTicketsAndSkipsForInboxDeny() async throws {
        let now = Date(timeIntervalSince1970: 1_764_115_200)
        let financial = ApprovalRequest(
            id: "fin-1",
            source: .botApproval,
            botId: "b1",
            botName: "Finance",
            runId: "r1",
            actionId: "a1",
            actionClass: .financial,
            title: "Wire funds",
            authorityTool: "bank.transfer",
            authorityTarget: "acct-9",
            payloadSha256: "sha1",
            botExplanation: "Vendor payout",
            reversible: false,
            tainted: false,
            policyEpoch: 1,
            createdAt: now,
            expiresAt: now.addingTimeInterval(300)
        )
        let standardSendBot = ApprovalRequest(
            id: "send-1",
            source: .botApproval,
            botId: "b2",
            botName: "Scout",
            runId: "r2",
            actionId: "a2",
            actionClass: .send,
            title: "Send digest",
            authorityTool: "mail.send",
            authorityTarget: "team@example.com",
            payloadSha256: "sha2",
            botExplanation: "Weekly update",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: now,
            expiresAt: now.addingTimeInterval(300)
        )
        let inboxItem = ApprovalRequest(
            id: "inb-1",
            source: .decisionInbox,
            botId: "proj-1",
            botName: "Desk Inbox",
            runId: "sess-1",
            actionId: "req-1",
            actionClass: .writeLocal,
            title: "Allow tool call",
            authorityTool: "inbox.approval",
            authorityTarget: "sess-1",
            payloadSha256: "req-1",
            botExplanation: "Run command",
            reversible: true,
            tainted: false,
            policyEpoch: 1,
            createdAt: now,
            expiresAt: now.addingTimeInterval(300)
        )

        let repo = StubInboxRepository()
        let failingBio = StubBiometrics(result: .failure(.biometricFailed("Cancelled")))
        let failingUseCase = ResolveApprovalUseCase(repository: repo, biometrics: failingBio, now: { now })

        do {
            _ = try await failingUseCase.execute(approval: financial, decision: .approve)
            XCTFail("Expected biometric failure to block financial approval")
        } catch let error as DomainError {
            XCTAssertEqual(error, .biometricFailed("Cancelled"))
        }
        XCTAssertEqual(failingBio.callCount, 1)
        XCTAssertNil(repo.lastSubmittedBiometric)

        do {
            _ = try await failingUseCase.execute(approval: standardSendBot, decision: .approve)
            XCTFail("Expected biometric failure to block remote mobile bot ticket approval")
        } catch let error as DomainError {
            XCTAssertEqual(error, .biometricFailed("Cancelled"))
        }
        XCTAssertEqual(failingBio.callCount, 2)
        XCTAssertNil(repo.lastSubmittedBiometric)

        let inboxDenyOutcome = try await failingUseCase.execute(approval: inboxItem, decision: .deny)
        XCTAssertTrue(inboxDenyOutcome.acceptedByServer)
        XCTAssertEqual(failingBio.callCount, 2)
        XCTAssertEqual(repo.lastSubmittedBiometric, false)

        let passingBio = StubBiometrics(result: .success(()))
        let passingUseCase = ResolveApprovalUseCase(repository: repo, biometrics: passingBio, now: { now })
        let approveOutcome = try await passingUseCase.execute(approval: financial, decision: .approve)
        XCTAssertTrue(approveOutcome.acceptedByServer)
        XCTAssertEqual(passingBio.callCount, 1)
        XCTAssertEqual(repo.lastSubmittedBiometric, true)

        let sendOutcome = try await passingUseCase.execute(approval: standardSendBot, decision: .approve)
        XCTAssertTrue(sendOutcome.acceptedByServer)
        XCTAssertEqual(passingBio.callCount, 2)
        XCTAssertEqual(repo.lastSubmittedBiometric, true)

        let expiredUseCase = ResolveApprovalUseCase(
            repository: repo,
            biometrics: passingBio,
            now: { now.addingTimeInterval(301) }
        )
        do {
            _ = try await expiredUseCase.execute(approval: financial, decision: .approve)
            XCTFail("Expected expired approval to fail")
        } catch let error as DomainError {
            XCTAssertEqual(error, .approvalExpired("fin-1"))
        }
    }

    func testGlobalHaltUseCaseAndPairingUseCase() async throws {
        let estopRepo = StubEstopRepository()
        let bio = StubBiometrics(result: .success(()))
        let halt = GlobalHaltUseCase(repository: estopRepo, biometrics: bio)

        let engaged = try await halt.engage(reason: "Suspicious egress")
        XCTAssertTrue(engaged.active)
        XCTAssertEqual(engaged.estopEpoch, 1)

        let deniedBio = StubBiometrics(result: .failure(.biometricFailed("취소됨")))
        let deniedHalt = GlobalHaltUseCase(repository: estopRepo, biometrics: deniedBio)
        do {
            _ = try await deniedHalt.release()
            XCTFail("Face ID가 거절되면 해제하지 않아야 합니다")
        } catch let error as DomainError {
            XCTAssertEqual(error, .biometricFailed("취소됨"))
        }
        XCTAssertTrue(estopRepo.current.active)

        let released = try await halt.release()
        XCTAssertFalse(released.active)
        XCTAssertEqual(bio.callCount, 1)

        let connRepo = StubConnectionRepository()
        let pair = PairRemoteHostUseCase(repository: connRepo)
        let directProfile = try await pair.execute(
            rawURI: "agentflow://pair?host=https://desk.tail.ts.net&token=cds_tok1&env=env-1",
            deviceLabel: "iPhone 16 Pro"
        )
        XCTAssertEqual(directProfile.id, "https://desk.tail.ts.net")
        XCTAssertEqual(directProfile.transport, .tailscaleMagicDNS)

        let attackerProfile = try await pair.execute(
            rawURI: "agentflow://pair?host=https://other.tail.ts.net&token=cds_other&env=https://desk.tail.ts.net",
            deviceLabel: "iPhone 16 Pro"
        )
        XCTAssertEqual(attackerProfile.id, "https://other.tail.ts.net")
        let savedTokens = await connRepo.savedTokens
        XCTAssertEqual(savedTokens["https://desk.tail.ts.net"], "cds_tok1")
        XCTAssertEqual(savedTokens["https://other.tail.ts.net"], "cds_other")

        let confirmation = try await pair.prepareConfirmation(
            rawURI: "agentflow://pair?host=https://desk.tail.ts.net&token=cds_replacement"
        )
        XCTAssertTrue(confirmation.willOverwriteExistingProfile)
        XCTAssertEqual(confirmation.existingProfile?.id, "https://desk.tail.ts.net")
        let tokensAfterPrepare = await connRepo.savedTokens
        XCTAssertEqual(tokensAfterPrepare["https://desk.tail.ts.net"], "cds_tok1")

        let exchangedProfile = try await pair.execute(
            rawURI: "afdesk-pair://v1?url=https://box.tail.ts.net&code=afp_123&env=env-2&scope=mobile:readonly",
            deviceLabel: "iPhone 16 Pro"
        )
        XCTAssertEqual(exchangedProfile.id, "https://box.tail.ts.net")
        XCTAssertEqual(exchangedProfile.scope, .readonly)
    }

    func testInMemoryTokenStoreRoundTrip() throws {
        let store = InMemoryTokenStore()
        try store.saveToken("cds_token_xyz", forKey: "host-1")
        XCTAssertEqual(store.loadToken(forKey: "host-1"), "cds_token_xyz")
        store.deleteToken(forKey: "host-1")
        XCTAssertNil(store.loadToken(forKey: "host-1"))
    }
}
