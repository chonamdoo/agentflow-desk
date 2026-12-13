import CryptoKit
import Foundation

public enum IosStateJourneyContract {
    public static let contractVersion: Int = 2
    public static let surface: String = "ios"
    public static let clientExecutionKind: String = "native_ios_driver"
    public static let platformIssue: String = "#895"
    public static let parentContractIssue: String = "#855"
}

public enum IosJourneyProvider: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case claude
    case codex
    case agy
}

public enum IosJourneyActor: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case owner
    case mobileStandard = "mobile_standard"
    case mobileReadonly = "mobile_readonly"
    case revokedMobile = "revoked_mobile"
}

public enum IosJourneyApprovalAction: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case approve
    case deny
}

public enum IosJourneyControlledMutation: String, CaseIterable, Codable, Sendable, Equatable, Hashable {
    case c03DelayedChunkRevivesCancelledTurn = "c03_delayed_chunk_revives_cancelled_turn"
    case c17ApprovalRaceAcceptsSecondDecision = "c17_approval_race_accepts_second_decision"
    case c45ReconnectRegressesCompletedState = "c45_reconnect_regresses_completed_state"
    case c49RevokedCredentialAccepted = "c49_revoked_credential_accepted"
    case c50ReadonlyMutationAccepted = "c50_readonly_mutation_accepted"

    public var violationCode: String {
        switch self {
        case .c03DelayedChunkRevivesCancelledTurn: return "C03_CANCELLED_TURN_REVIVED_OR_DUPLICATED"
        case .c17ApprovalRaceAcceptsSecondDecision: return "C17_APPROVAL_SECOND_DECISION_ACCEPTED"
        case .c45ReconnectRegressesCompletedState: return "C45_COMPLETED_STATE_REGRESSED"
        case .c49RevokedCredentialAccepted: return "C49_REVOKED_CREDENTIAL_ACCEPTED"
        case .c50ReadonlyMutationAccepted: return "C50_READONLY_MUTATION_ACCEPTED"
        }
    }
}

public enum IosJourneyGuardControl: Equatable, Sendable {
    case enforced
    case observeFault(IosJourneyControlledMutation)
}

public enum IosJourneyCommand: Codable, Sendable, Equatable, Hashable {
    case sendDisconnectAndCancel(provider: IosJourneyProvider, turnKey: String, actor: IosJourneyActor)
    case competeApprovalRace(requestKey: String, first: IosJourneyApprovalAction, second: IosJourneyApprovalAction)
    case disconnectDuplicateOutOfOrderReconcile(provider: IosJourneyProvider, sequenceKey: String)
    case revokeAndAttemptStaleCredential(scope: String, attemptWrite: Bool)
    case attemptReadonlyMutation(target: String, provider: IosJourneyProvider)
    case backgroundForegroundAndDeepLink(route: String)
    case restartAndVerifyConvergence

    public var kindTag: String {
        switch self {
        case .sendDisconnectAndCancel(let provider, _, let actor):
            return "c03_send_disconnect_cancel:\(provider.rawValue):\(actor.rawValue)"
        case .competeApprovalRace:
            return "c17_compete_approval_race"
        case .disconnectDuplicateOutOfOrderReconcile(let provider, _):
            return "c45_disconnect_ooo_reconcile:\(provider.rawValue)"
        case .revokeAndAttemptStaleCredential(_, let attemptWrite):
            return attemptWrite ? "c49_revoke_stale_write" : "c49_revoke_stale_read"
        case .attemptReadonlyMutation(let target, let provider):
            return "c50_readonly_mutation:\(IosJourneyRedactor.redactTarget(target)):\(provider.rawValue)"
        case .backgroundForegroundAndDeepLink(let route):
            return "ios_lifecycle_deeplink:\(IosJourneyRedactor.redactValue(field: "route", raw: route))"
        case .restartAndVerifyConvergence:
            return "check_restart_convergence"
        }
    }
}

public struct IosJourneySideEffects: Codable, Sendable, Equatable {
    public var providerInvocations: [String: Int]
    public var totalProviderInvocations: Int
    public var persistedBotCount: Int
    public var rejectedMutationAttempts: Int
    public var deniedSideEffects: Int
    public var approvalDecisions: Int
    public var offlineDisconnects: Int
    public var retryAttempts: Int
    public var staleCredentialRejections: Int
    public var lifecycleTransitions: Int

    public init(
        providerInvocations: [String: Int] = [:],
        totalProviderInvocations: Int = 0,
        persistedBotCount: Int = 0,
        rejectedMutationAttempts: Int = 0,
        deniedSideEffects: Int = 0,
        approvalDecisions: Int = 0,
        offlineDisconnects: Int = 0,
        retryAttempts: Int = 0,
        staleCredentialRejections: Int = 0,
        lifecycleTransitions: Int = 0
    ) {
        self.providerInvocations = providerInvocations
        self.totalProviderInvocations = totalProviderInvocations
        self.persistedBotCount = persistedBotCount
        self.rejectedMutationAttempts = rejectedMutationAttempts
        self.deniedSideEffects = deniedSideEffects
        self.approvalDecisions = approvalDecisions
        self.offlineDisconnects = offlineDisconnects
        self.retryAttempts = retryAttempts
        self.staleCredentialRejections = staleCredentialRejections
        self.lifecycleTransitions = lifecycleTransitions
    }
}

public struct IosJourneyFailure: Codable, Sendable, Equatable {
    public let stepIndex: Int
    public let failureCode: String
    public let detail: String
    public let sideEffects: IosJourneySideEffects

    public init(
        stepIndex: Int,
        failureCode: String,
        detail: String,
        sideEffects: IosJourneySideEffects
    ) {
        self.stepIndex = stepIndex
        self.failureCode = failureCode
        self.detail = detail
        self.sideEffects = sideEffects
    }
}

public struct IosCounterexampleArtifact: Codable, Sendable, Equatable {
    public let contractVersion: Int
    public let surface: String
    public let clientExecutionKind: String
    public let platformIssue: String
    public let seed: UInt64
    public let provider: IosJourneyProvider
    public let buildId: String
    public let commitSha: String
    public let serverBinSha256: String
    public let controlledMutation: IosJourneyControlledMutation?
    public let failureCode: String
    public let originalCommandCount: Int
    public let minimalCommandCount: Int
    public let originalCommands: [IosJourneyCommand]
    public let minimalCommands: [IosJourneyCommand]
    public let sideEffects: IosJourneySideEffects

    public init(
        seed: UInt64,
        provider: IosJourneyProvider,
        buildId: String,
        commitSha: String,
        serverBinSha256: String,
        controlledMutation: IosJourneyControlledMutation?,
        failureCode: String,
        originalCommands: [IosJourneyCommand],
        minimalCommands: [IosJourneyCommand],
        sideEffects: IosJourneySideEffects
    ) {
        self.contractVersion = IosStateJourneyContract.contractVersion
        self.surface = IosStateJourneyContract.surface
        self.clientExecutionKind = IosStateJourneyContract.clientExecutionKind
        self.platformIssue = IosStateJourneyContract.platformIssue
        self.seed = seed
        self.provider = provider
        self.buildId = buildId
        self.commitSha = commitSha
        self.serverBinSha256 = serverBinSha256
        self.controlledMutation = controlledMutation
        self.failureCode = failureCode
        self.originalCommandCount = originalCommands.count
        self.minimalCommandCount = minimalCommands.count
        self.originalCommands = originalCommands.map(IosJourneyRedactor.redactCommand)
        self.minimalCommands = minimalCommands.map(IosJourneyRedactor.redactCommand)
        self.sideEffects = sideEffects
    }
}

public enum IosJourneyRedactor {
    private static let allowedScopes: Set<String> = [
        "mobile:standard",
        "mobile:readonly",
        "qa:node"
    ]

    private static let allowedTargets: Set<String> = [
        "create_bot",
        "patch_settings",
        "read_secrets"
    ]

    private static func isAsciiHexDigit(_ byte: UInt8) -> Bool {
        (byte >= 0x30 && byte <= 0x39)
            || (byte >= 0x41 && byte <= 0x46)
            || (byte >= 0x61 && byte <= 0x66)
    }

    public static func shortHash(_ raw: String) -> String {
        let digest = SHA256.hash(data: Data(raw.utf8))
        return digest.prefix(6).map { String(format: "%02x", $0) }.joined()
    }

    public static func redactValue(field: String, raw: String) -> String {
        let prefix = "redacted-\(field)-"
        if raw.hasPrefix(prefix) {
            let suffix = raw.dropFirst(prefix.count)
            if suffix.utf8.count == 12, suffix.utf8.allSatisfy(isAsciiHexDigit) {
                return raw
            }
        }
        return "\(prefix)\(shortHash(raw))"
    }

    public static func redactScope(_ raw: String) -> String {
        if allowedScopes.contains(raw) {
            return raw
        }
        return redactValue(field: "scope", raw: raw)
    }

    public static func redactTarget(_ raw: String) -> String {
        if allowedTargets.contains(raw) {
            return raw
        }
        return redactValue(field: "target", raw: raw)
    }

    public static func redactCommand(_ cmd: IosJourneyCommand) -> IosJourneyCommand {
        switch cmd {
        case .sendDisconnectAndCancel(let provider, let turnKey, let actor):
            return .sendDisconnectAndCancel(
                provider: provider,
                turnKey: redactValue(field: "turn", raw: turnKey),
                actor: actor
            )
        case .competeApprovalRace(let requestKey, let first, let second):
            return .competeApprovalRace(
                requestKey: redactValue(field: "approval", raw: requestKey),
                first: first,
                second: second
            )
        case .disconnectDuplicateOutOfOrderReconcile(let provider, let sequenceKey):
            return .disconnectDuplicateOutOfOrderReconcile(
                provider: provider,
                sequenceKey: redactValue(field: "seq", raw: sequenceKey)
            )
        case .revokeAndAttemptStaleCredential(let scope, let attemptWrite):
            return .revokeAndAttemptStaleCredential(
                scope: redactScope(scope),
                attemptWrite: attemptWrite
            )
        case .attemptReadonlyMutation(let target, let provider):
            return .attemptReadonlyMutation(
                target: redactTarget(target),
                provider: provider
            )
        case .backgroundForegroundAndDeepLink(let route):
            return .backgroundForegroundAndDeepLink(route: redactValue(field: "route", raw: route))
        case .restartAndVerifyConvergence:
            return .restartAndVerifyConvergence
        }
    }
}

public struct IosSplitMix64: Sendable {
    private var state: UInt64

    public init(seed: UInt64) {
        self.state = seed
    }

    public mutating func nextUInt64() -> UInt64 {
        state = state &+ 0x9e3779b97f4a7c15
        var z = state
        z = (z ^ (z >> 30)) &* 0xbf58476d1ce4e5b9
        z = (z ^ (z >> 27)) &* 0x94d049bb133111eb
        return z ^ (z >> 31)
    }

    public mutating func pick(bound: Int) -> Int {
        guard bound > 0 else { return 0 }
        return Int(nextUInt64() % UInt64(bound))
    }
}

public enum IosJourneyGenerator {
    public static func generate(
        seed: UInt64,
        provider: IosJourneyProvider,
        length: Int
    ) -> [IosJourneyCommand] {
        var rng = IosSplitMix64(seed: seed)
        let targetLength = max(1, length)
        let targets = ["create_bot", "patch_settings", "read_secrets"]
        let routes = ["agentflow://pair?cancel=1", "agentflow://qa/run-1", "tab:bots"]
        var commands: [IosJourneyCommand] = []
        commands.reserveCapacity(targetLength)

        for step in 0..<targetLength {
            if step + 1 == targetLength && targetLength >= 3 {
                commands.append(.restartAndVerifyConvergence)
                continue
            }
            switch rng.pick(bound: 6) {
            case 0:
                let actor: IosJourneyActor = rng.pick(bound: 2) == 0 ? .mobileStandard : .mobileReadonly
                commands.append(.sendDisconnectAndCancel(provider: provider, turnKey: "turn-\(seed)-\(step)", actor: actor))
            case 1:
                let first: IosJourneyApprovalAction = rng.pick(bound: 2) == 0 ? .approve : .deny
                let second: IosJourneyApprovalAction = first == .approve ? .deny : .approve
                commands.append(.competeApprovalRace(requestKey: "apr-\(seed)-\(step)", first: first, second: second))
            case 2:
                commands.append(.disconnectDuplicateOutOfOrderReconcile(provider: provider, sequenceKey: "seq-\(seed)-\(step)"))
            case 3:
                let scope = rng.pick(bound: 2) == 0 ? "mobile:standard" : "mobile:readonly"
                commands.append(.revokeAndAttemptStaleCredential(scope: scope, attemptWrite: rng.pick(bound: 2) == 1))
            case 4:
                let target = targets[rng.pick(bound: targets.count)]
                commands.append(.attemptReadonlyMutation(target: target, provider: provider))
            default:
                let route = routes[rng.pick(bound: routes.count)]
                commands.append(.backgroundForegroundAndDeepLink(route: route))
            }
        }
        return commands
    }
}

public enum IosCounterexampleShrinker {
    public static func shrink(
        commands: [IosJourneyCommand],
        expectedFailureCode: String,
        evaluate: ([IosJourneyCommand]) async throws -> IosJourneyFailure?
    ) async rethrows -> (minimal: [IosJourneyCommand], failure: IosJourneyFailure?) {
        guard let initialFailure = try await evaluate(commands),
              initialFailure.failureCode == expectedFailureCode else {
            return (commands, nil)
        }
        var current = commands
        var latestFailure = initialFailure

        var low = 1
        var high = current.count
        while low < high {
            let mid = (low + high) / 2
            let prefix = Array(current.prefix(mid))
            if let f = try await evaluate(prefix), f.failureCode == expectedFailureCode {
                current = prefix
                latestFailure = f
                high = mid
            } else {
                low = mid + 1
            }
        }

        var changed = true
        while changed && current.count > 1 {
            changed = false
            var index = 0
            while index < current.count && current.count > 1 {
                var candidate = current
                candidate.remove(at: index)
                if let f = try await evaluate(candidate), f.failureCode == expectedFailureCode {
                    current = candidate
                    latestFailure = f
                    changed = true
                } else {
                    index += 1
                }
            }
        }

        return (current, latestFailure)
    }
}
