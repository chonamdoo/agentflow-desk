import Foundation

public enum RemoteContinuityContract {
    public static let capabilityId = "remote.encrypted"
    public static let capabilitiesSchema = 1
}

public enum RemoteRelayLifecycleState: String, Sendable, Equatable {
    case idle
    case connecting
    case connected
    case disconnected
}

public enum RemoteNetworkLifecycleKind: String, Sendable, Equatable {
    case unknown
    case wifi
    case cellular
    case ethernet
    case online
    case offline
}

public struct RemoteLifecycleRequestToken: Sendable, Equatable {
    public let hostId: String?
    public let connectionEpoch: UInt64
    public let permissionEpoch: UInt64
    public let revoked: Bool
}

public enum RemoteResponseRejectionReason: String, Sendable, Equatable {
    case revoked
    case staleHost
    case staleEpoch
    case stalePermissionEpoch
}

public enum RemoteResponseDisposition: Sendable, Equatable {
    case accept
    case discard(RemoteResponseRejectionReason)
}

public struct RemoteReadRecoveryPlan: Sendable, Equatable {
    public let hostId: String?
    public let connectionEpoch: UInt64
    public let permissionEpoch: UInt64
    public let wsFromSeq: Int64
    public let agUiLastEventId: String?
    public let computerLastEventId: String?
    public let requiresResync: Bool
}

public struct RemoteDisconnectLifecycleOutcome: Sendable, Equatable {
    public let relayState: RemoteRelayLifecycleState
    public let connectionEpoch: UInt64
    public let readRecoveryPending: Bool
    public let autoResendMutations: Int
    public let calledAbort: Bool
    public let calledHoldDisconnect: Bool
}

public struct RemoteNetworkChangeLifecycleOutcome: Sendable, Equatable {
    public let networkKind: RemoteNetworkLifecycleKind
    public let relayState: RemoteRelayLifecycleState
    public let treatedAsRevocation: Bool
    public let treatedAsUserAbort: Bool
    public let autoResendMutations: Int
}

public struct RemoteRevocationLifecycleOutcome: Sendable, Equatable {
    public let revoked: Bool
    public let connectionEpoch: UInt64
    public let permissionEpoch: UInt64
    public let clearedReadState: Bool
    public let clearedMutations: Bool
    public let autoResendMutations: Int
}

public enum RemoteBackgroundReturnReason: String, Sendable, Equatable {
    case revoked
    case recoveryPending
    case relayNotConnected
    case connected
}

public struct RemoteBackgroundReturnOutcome: Sendable, Equatable {
    public let shouldRecoverReads: Bool
    public let readPlan: RemoteReadRecoveryPlan?
    public let autoResendMutations: Int
    public let reason: RemoteBackgroundReturnReason
}

public enum RemoteMutationRejectionReason: String, Sendable, Equatable {
    case revoked
    case staleHost
    case staleEpoch
    case stalePermissionEpoch
    case readNotMutation
    case duplicateInFlight
    case duplicateSettled
}

public struct RemoteMutationRegistrationResult: Sendable, Equatable {
    public let accepted: Bool
    public let rejection: RemoteMutationRejectionReason?
    public let autoRetryAllowed: Bool
    public let idempotencyContractExists: Bool
    public let zeroRttForbidden: Bool
}

public struct RemoteContinuityLifecycleSnapshot: Sendable, Equatable {
    public let hostId: String?
    public let connectionEpoch: UInt64
    public let permissionEpoch: UInt64
    public let optInEnabled: Bool
    public let serverCapabilityAvailable: Bool
    public let requiredVerificationPassed: Bool
    public let encryptedRemoteExposed: Bool
    public let revoked: Bool
    public let relayState: RemoteRelayLifecycleState
    public let networkKind: RemoteNetworkLifecycleKind
    public let readRecoveryPending: Bool
    public let lastWsSeq: Int64
    public let lastAgUiEventId: String?
    public let lastComputerEventId: String?
    public let inFlightMutationCount: Int
    public let settledMutationCount: Int
}

public enum RemoteContinuityAvailabilityGate {
    public static func isCapabilityAvailable(
        schema: Int?,
        itemState: String?
    ) -> Bool {
        schema == RemoteContinuityContract.capabilitiesSchema && itemState == "available"
    }

    public static func isExposureAllowed(
        optInEnabled: Bool,
        capabilitiesSchema: Int?,
        capabilityState: String?,
        requiredVerificationPassed: Bool
    ) -> Bool {
        optInEnabled
            && requiredVerificationPassed
            && isCapabilityAvailable(schema: capabilitiesSchema, itemState: capabilityState)
    }
}

public final class RemoteContinuityLifecycle: @unchecked Sendable {
    private static let maxSettledMutations = 512

    private let lock = NSLock()
    public let adapter: RemoteContinuityAdapter

    private var hostId: String?
    private var optInEnabled: Bool
    private var serverCapabilityAvailable = false
    private var requiredVerificationPassed: Bool
    private var connectionEpoch: UInt64 = 0
    private var permissionEpoch: UInt64 = 0
    private var revoked = false
    private var relayState: RemoteRelayLifecycleState = .idle
    private var networkKind: RemoteNetworkLifecycleKind = .unknown
    private var readRecoveryPending = false
    private var lastWsSeq: Int64 = 0
    private var lastAgUiEventId: String?
    private var lastComputerEventId: String?
    private var inFlightMutations: [String: RemoteRequestKind] = [:]
    private var settledMutations: Set<String> = []
    private var settledOrder: [String] = []

    public init(
        adapter: RemoteContinuityAdapter = RemoteContinuityAdapter(
            hostId: "unpaired",
            deviceId: "unpaired",
            isEncryptedRemoteEnabled: false
        ),
        hostId: String? = nil,
        optInEnabled: Bool = false,
        requiredVerificationPassed: Bool = false
    ) {
        self.adapter = adapter
        self.hostId = hostId
        self.optInEnabled = optInEnabled
        self.requiredVerificationPassed = requiredVerificationPassed
    }

    public var isEncryptedRemoteExposed: Bool {
        lock.withLock { canExposeLocked() }
    }

    @discardableResult
    public func updateAvailability(
        optInEnabled: Bool? = nil,
        capabilitiesSchema: Int? = nil,
        capabilityState: String? = nil,
        updateCapability: Bool = false,
        requiredVerificationPassed: Bool? = nil
    ) -> Bool {
        lock.withLock {
            guard !revoked else {
                self.optInEnabled = false
                self.serverCapabilityAvailable = false
                self.requiredVerificationPassed = false
                return false
            }
            if let optInEnabled {
                self.optInEnabled = optInEnabled
            }
            if updateCapability {
                self.serverCapabilityAvailable = RemoteContinuityAvailabilityGate.isCapabilityAvailable(
                    schema: capabilitiesSchema,
                    itemState: capabilityState
                )
            }
            if let requiredVerificationPassed {
                self.requiredVerificationPassed = requiredVerificationPassed
            }
            return canExposeLocked()
        }
    }

    public func captureRequestToken() -> RemoteLifecycleRequestToken {
        lock.withLock {
            RemoteLifecycleRequestToken(
                hostId: hostId,
                connectionEpoch: connectionEpoch,
                permissionEpoch: permissionEpoch,
                revoked: revoked
            )
        }
    }

    public func shouldAcceptResponse(_ token: RemoteLifecycleRequestToken) -> RemoteResponseDisposition {
        lock.withLock { acceptDispositionLocked(token) }
    }

    @discardableResult
    public func onHostSwitched(
        to nextHostId: String?,
        nowMs: Int64 = RemoteContinuityLifecycle.currentUnixMs()
    ) -> RemoteContinuityLifecycleSnapshot {
        let shouldNotifyAdapter: Bool = lock.withLock {
            guard nextHostId != hostId else {
                return false
            }
            let notify = adapter.isEncryptedRemoteEnabled && adapter.stateMachine.isTrusted
            hostId = nextHostId
            connectionEpoch &+= 1
            serverCapabilityAvailable = false
            requiredVerificationPassed = false
            relayState = .idle
            readRecoveryPending = false
            resetReadCursorsLocked()
            clearMutationTrackingLocked()
            return notify
        }
        if shouldNotifyAdapter {
            _ = adapter.handleDisconnect(.transportLost, nowMs: nowMs)
        }
        return snapshot()
    }

    public func onRelayConnected() {
        lock.withLock {
            guard !revoked else { return }
            relayState = .connected
            readRecoveryPending = false
        }
    }

    @discardableResult
    public func onRelayDisconnected(nowMs: Int64 = RemoteContinuityLifecycle.currentUnixMs()) -> RemoteDisconnectLifecycleOutcome {
        let outcome = lock.withLock { () -> (RemoteDisconnectLifecycleOutcome, Bool) in
            connectionEpoch &+= 1
            relayState = .disconnected
            readRecoveryPending = !revoked
            let notify = adapter.isEncryptedRemoteEnabled && adapter.stateMachine.isTrusted
            let result = RemoteDisconnectLifecycleOutcome(
                relayState: relayState,
                connectionEpoch: connectionEpoch,
                readRecoveryPending: readRecoveryPending,
                autoResendMutations: 0,
                calledAbort: false,
                calledHoldDisconnect: false
            )
            return (result, notify)
        }
        if outcome.1 {
            _ = adapter.handleDisconnect(.transportLost, nowMs: nowMs)
        }
        return outcome.0
    }

    @discardableResult
    public func onNetworkChanged(_ kind: RemoteNetworkLifecycleKind) -> RemoteNetworkChangeLifecycleOutcome {
        let (result, shouldResetLanDwell) = lock.withLock {
            networkKind = kind
            let reset = adapter.isEncryptedRemoteEnabled
                && adapter.stateMachine.isTrusted
                && (kind == .offline || kind == .cellular)
            return (
                RemoteNetworkChangeLifecycleOutcome(
                    networkKind: networkKind,
                    relayState: relayState,
                    treatedAsRevocation: false,
                    treatedAsUserAbort: false,
                    autoResendMutations: 0
                ),
                reset
            )
        }
        if shouldResetLanDwell {
            adapter.routeController.resetLanDwell()
        }
        return result
    }

    @discardableResult
    public func onPermissionRevoked(nowMs: Int64 = RemoteContinuityLifecycle.currentUnixMs()) -> RemoteRevocationLifecycleOutcome {
        let result = lock.withLock { () -> RemoteRevocationLifecycleOutcome in
            revoked = true
            connectionEpoch &+= 1
            permissionEpoch &+= 1
            optInEnabled = false
            serverCapabilityAvailable = false
            requiredVerificationPassed = false
            relayState = .disconnected
            readRecoveryPending = false
            resetReadCursorsLocked()
            clearMutationTrackingLocked()
            return RemoteRevocationLifecycleOutcome(
                revoked: true,
                connectionEpoch: connectionEpoch,
                permissionEpoch: permissionEpoch,
                clearedReadState: true,
                clearedMutations: true,
                autoResendMutations: 0
            )
        }
        _ = adapter.handleDisconnect(.deviceRevoked, nowMs: nowMs)
        return result
    }

    @discardableResult
    public func onBackgroundReturn() -> RemoteBackgroundReturnOutcome {
        lock.withLock {
            guard !revoked else {
                return RemoteBackgroundReturnOutcome(
                    shouldRecoverReads: false,
                    readPlan: nil,
                    autoResendMutations: 0,
                    reason: .revoked
                )
            }
            if readRecoveryPending {
                return RemoteBackgroundReturnOutcome(
                    shouldRecoverReads: true,
                    readPlan: buildReadRecoveryPlanLocked(),
                    autoResendMutations: 0,
                    reason: .recoveryPending
                )
            }
            if relayState != .connected {
                readRecoveryPending = true
                return RemoteBackgroundReturnOutcome(
                    shouldRecoverReads: true,
                    readPlan: buildReadRecoveryPlanLocked(),
                    autoResendMutations: 0,
                    reason: .relayNotConnected
                )
            }
            return RemoteBackgroundReturnOutcome(
                shouldRecoverReads: false,
                readPlan: nil,
                autoResendMutations: 0,
                reason: .connected
            )
        }
    }

    @discardableResult
    public func onUserAbort(nowMs: Int64 = RemoteContinuityLifecycle.currentUnixMs()) -> Bool {
        let allowed = lock.withLock {
            !revoked && adapter.isEncryptedRemoteEnabled && adapter.stateMachine.isTrusted
        }
        guard allowed else { return false }
        return adapter.handleDisconnect(.userAbort, nowMs: nowMs).shouldInvokeAfAbort
    }

    @discardableResult
    public func recordReadCursor(
        wsSeq: Int64? = nil,
        agUiLastEventId: String? = nil,
        computerLastEventId: String? = nil,
        uiApplied: Bool
    ) -> Bool {
        lock.withLock {
            guard !revoked, uiApplied else { return false }
            if let wsSeq, wsSeq > lastWsSeq {
                lastWsSeq = wsSeq
            }
            if let agUiLastEventId {
                lastAgUiEventId = agUiLastEventId
            }
            if let computerLastEventId {
                lastComputerEventId = computerLastEventId
            }
            return true
        }
    }

    public func buildReadRecoveryPlan() -> RemoteReadRecoveryPlan {
        lock.withLock { buildReadRecoveryPlanLocked() }
    }

    @discardableResult
    public func registerMutation(
        request: RemoteRequestDescriptor,
        token: RemoteLifecycleRequestToken? = nil
    ) -> RemoteMutationRegistrationResult {
        let zeroRttForbidden = request.kind != .idempotentRead
        let idempotencyContractExists = RemoteRetryPolicy.canAutoRetry(request: request)
        return lock.withLock {
            if let token {
                if case let .discard(reason) = acceptDispositionLocked(token) {
                    return RemoteMutationRegistrationResult(
                        accepted: false,
                        rejection: mapRejection(reason),
                        autoRetryAllowed: false,
                        idempotencyContractExists: idempotencyContractExists,
                        zeroRttForbidden: zeroRttForbidden
                    )
                }
            } else if revoked {
                return RemoteMutationRegistrationResult(
                    accepted: false,
                    rejection: .revoked,
                    autoRetryAllowed: false,
                    idempotencyContractExists: idempotencyContractExists,
                    zeroRttForbidden: zeroRttForbidden
                )
            }
            if request.kind == .idempotentRead {
                return RemoteMutationRegistrationResult(
                    accepted: false,
                    rejection: .readNotMutation,
                    autoRetryAllowed: false,
                    idempotencyContractExists: true,
                    zeroRttForbidden: false
                )
            }
            let key = mutationKeyLocked(request)
            if inFlightMutations[key] != nil {
                return RemoteMutationRegistrationResult(
                    accepted: false,
                    rejection: .duplicateInFlight,
                    autoRetryAllowed: false,
                    idempotencyContractExists: idempotencyContractExists,
                    zeroRttForbidden: zeroRttForbidden
                )
            }
            if idempotencyContractExists && settledMutations.contains(key) {
                return RemoteMutationRegistrationResult(
                    accepted: false,
                    rejection: .duplicateSettled,
                    autoRetryAllowed: false,
                    idempotencyContractExists: idempotencyContractExists,
                    zeroRttForbidden: zeroRttForbidden
                )
            }
            inFlightMutations[key] = request.kind
            return RemoteMutationRegistrationResult(
                accepted: true,
                rejection: nil,
                autoRetryAllowed: false,
                idempotencyContractExists: idempotencyContractExists,
                zeroRttForbidden: zeroRttForbidden
            )
        }
    }

    @discardableResult
    public func settleMutation(
        request: RemoteRequestDescriptor,
        token: RemoteLifecycleRequestToken? = nil
    ) -> Bool {
        lock.withLock {
            if let token {
                guard case .accept = acceptDispositionLocked(token) else { return false }
            }
            guard !revoked else { return false }
            let key = mutationKeyLocked(request)
            let removed = inFlightMutations.removeValue(forKey: key) != nil
            if RemoteRetryPolicy.canAutoRetry(request: request) && !settledMutations.contains(key) {
                settledMutations.insert(key)
                settledOrder.append(key)
                if settledOrder.count > Self.maxSettledMutations {
                    let oldest = settledOrder.removeFirst()
                    settledMutations.remove(oldest)
                }
            }
            return removed
        }
    }

    public func snapshot() -> RemoteContinuityLifecycleSnapshot {
        lock.withLock {
            RemoteContinuityLifecycleSnapshot(
                hostId: hostId,
                connectionEpoch: connectionEpoch,
                permissionEpoch: permissionEpoch,
                optInEnabled: optInEnabled,
                serverCapabilityAvailable: serverCapabilityAvailable,
                requiredVerificationPassed: requiredVerificationPassed,
                encryptedRemoteExposed: canExposeLocked(),
                revoked: revoked,
                relayState: relayState,
                networkKind: networkKind,
                readRecoveryPending: readRecoveryPending,
                lastWsSeq: lastWsSeq,
                lastAgUiEventId: lastAgUiEventId,
                lastComputerEventId: lastComputerEventId,
                inFlightMutationCount: inFlightMutations.count,
                settledMutationCount: settledMutations.count
            )
        }
    }

    private func canExposeLocked() -> Bool {
        !revoked && optInEnabled && serverCapabilityAvailable && requiredVerificationPassed
    }

    private func acceptDispositionLocked(_ token: RemoteLifecycleRequestToken) -> RemoteResponseDisposition {
        if revoked || token.revoked {
            return .discard(.revoked)
        }
        if token.hostId != hostId {
            return .discard(.staleHost)
        }
        if token.connectionEpoch != connectionEpoch {
            return .discard(.staleEpoch)
        }
        if token.permissionEpoch != permissionEpoch {
            return .discard(.stalePermissionEpoch)
        }
        return .accept
    }

    private func buildReadRecoveryPlanLocked() -> RemoteReadRecoveryPlan {
        RemoteReadRecoveryPlan(
            hostId: hostId,
            connectionEpoch: connectionEpoch,
            permissionEpoch: permissionEpoch,
            wsFromSeq: lastWsSeq,
            agUiLastEventId: lastAgUiEventId,
            computerLastEventId: lastComputerEventId,
            requiresResync: readRecoveryPending
        )
    }

    private func mutationKeyLocked(_ request: RemoteRequestDescriptor) -> String {
        let scope = hostId ?? ""
        let trimmed = request.clientMessageId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let suffix = trimmed.isEmpty ? "__op:\(request.kind.rawValue)" : trimmed
        return "\(scope)\0\(request.kind.rawValue)\0\(suffix)"
    }

    private func resetReadCursorsLocked() {
        lastWsSeq = 0
        lastAgUiEventId = nil
        lastComputerEventId = nil
    }

    private func clearMutationTrackingLocked() {
        inFlightMutations.removeAll()
        settledMutations.removeAll()
        settledOrder.removeAll()
    }

    private func mapRejection(_ reason: RemoteResponseRejectionReason) -> RemoteMutationRejectionReason {
        switch reason {
        case .revoked:
            return .revoked
        case .staleHost:
            return .staleHost
        case .staleEpoch:
            return .staleEpoch
        case .stalePermissionEpoch:
            return .stalePermissionEpoch
        }
    }

    public static func currentUnixMs() -> Int64 {
        Int64(Date().timeIntervalSince1970 * 1_000)
    }
}
