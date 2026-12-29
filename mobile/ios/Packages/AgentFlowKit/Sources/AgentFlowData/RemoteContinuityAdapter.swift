import AgentFlowDomain
import CryptoKit
import Foundation
import Network

public enum RemoteNetworkPathStatus: String, Codable, Sendable, Equatable {
    case satisfied
    case unsatisfied
    case requiresConnection
}

public enum RemoteNetworkTransportKind: String, Codable, Sendable, Equatable {
    case wifi
    case cellular
    case wired
    case other
    case none
}

public struct RemoteNetworkPathSnapshot: Codable, Sendable, Equatable {
    public let status: RemoteNetworkPathStatus
    public let transportKind: RemoteNetworkTransportKind
    public let isExpensive: Bool
    public let isConstrained: Bool
    public let observedAtMs: Int64

    public init(
        status: RemoteNetworkPathStatus,
        transportKind: RemoteNetworkTransportKind,
        isExpensive: Bool,
        isConstrained: Bool,
        observedAtMs: Int64
    ) {
        self.status = status
        self.transportKind = transportKind
        self.isExpensive = isExpensive
        self.isConstrained = isConstrained
        self.observedAtMs = observedAtMs
    }
}

public protocol RemoteNetworkPathProviding: AnyObject, Sendable {
    func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void)
    func stop()
}

public final class NWPathMonitorProvider: RemoteNetworkPathProviding, @unchecked Sendable {
    private let lifecycleLock = NSLock()
    private let stateLock = NSLock()
    private let queue = DispatchQueue(label: "app.agentflow.encrypted-remote.path")
    private let clockMs: @Sendable () -> Int64
    private var monitor: NWPathMonitor?
    private var monitorGeneration: UInt64 = 0

    public init(clockMs: @escaping @Sendable () -> Int64 = { Int64(Date().timeIntervalSince1970 * 1_000) }) {
        self.clockMs = clockMs
    }

    deinit {
        stop()
    }

    public func start(onUpdate: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }

        stateLock.lock()
        let previous = monitor
        monitor = nil
        let (nextGeneration, overflow) = monitorGeneration.addingReportingOverflow(1)
        if overflow {
            stateLock.unlock()
            previous?.pathUpdateHandler = nil
            previous?.cancel()
            return
        }
        monitorGeneration = nextGeneration
        let nextMonitor = NWPathMonitor()
        monitor = nextMonitor
        stateLock.unlock()

        previous?.pathUpdateHandler = nil
        previous?.cancel()

        let clock = clockMs
        nextMonitor.pathUpdateHandler = { [weak self, weak nextMonitor] path in
            guard let self, let activeMonitor = nextMonitor else { return }
            self.stateLock.lock()
            let stillCurrent = self.monitorGeneration == nextGeneration && self.monitor === activeMonitor
            self.stateLock.unlock()
            guard stillCurrent else { return }
            let snapshot = Self.snapshot(from: path, observedAtMs: clock())
            onUpdate(snapshot)
        }
        nextMonitor.start(queue: queue)
    }

    public func stop() {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }

        stateLock.lock()
        let (nextGeneration, overflow) = monitorGeneration.addingReportingOverflow(1)
        monitorGeneration = overflow ? UInt64.max : nextGeneration
        let current = monitor
        monitor = nil
        stateLock.unlock()

        current?.pathUpdateHandler = nil
        current?.cancel()
    }

    private static func snapshot(from path: NWPath, observedAtMs: Int64) -> RemoteNetworkPathSnapshot {
        let status: RemoteNetworkPathStatus
        switch path.status {
        case .satisfied:
            status = .satisfied
        case .unsatisfied:
            status = .unsatisfied
        case .requiresConnection:
            status = .requiresConnection
        @unknown default:
            status = .unsatisfied
        }

        let transportKind: RemoteNetworkTransportKind
        if status == .unsatisfied {
            transportKind = .none
        } else if path.usesInterfaceType(.wifi) {
            transportKind = .wifi
        } else if path.usesInterfaceType(.cellular) {
            transportKind = .cellular
        } else if path.usesInterfaceType(.wiredEthernet) {
            transportKind = .wired
        } else if path.usesInterfaceType(.other) {
            transportKind = .other
        } else {
            transportKind = .none
        }

        return RemoteNetworkPathSnapshot(
            status: status,
            transportKind: transportKind,
            isExpensive: path.isExpensive,
            isConstrained: path.isConstrained,
            observedAtMs: observedAtMs
        )
    }
}

public final class EncryptedRemotePathObserver: @unchecked Sendable {
    private let stateLock = NSLock()
    private let provider: any RemoteNetworkPathProviding
    public let isEncryptedRemoteEnabled: Bool
    private var monitoring = false
    private var observerGeneration: UInt64 = 0
    private var appliedGeneration: UInt64 = 0
    private var appliedMonitoring = false
    private var reconciling = false
    private var activeToken: UInt64 = 0
    private var stopFloorToken: UInt64 = 0
    private var providerRunning = false
    private var desiredHandler: (@Sendable (RemoteNetworkPathSnapshot) -> Void)?
    private var cachedSnapshot: RemoteNetworkPathSnapshot?

    public init(
        provider: any RemoteNetworkPathProviding = NWPathMonitorProvider(),
        isEncryptedRemoteEnabled: Bool = false
    ) {
        self.provider = provider
        self.isEncryptedRemoteEnabled = isEncryptedRemoteEnabled
    }

    deinit {
        stopAll()
    }

    public var isMonitoring: Bool {
        stateLock.lock()
        defer { stateLock.unlock() }
        return monitoring
    }

    public var latestSnapshot: RemoteNetworkPathSnapshot? {
        stateLock.lock()
        defer { stateLock.unlock() }
        return cachedSnapshot
    }

    public func start(onChange: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
        startInternal(explicitToken: nil, onChange: onChange)
    }

    public func start(
        token: UInt64,
        onChange: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void
    ) {
        guard token > 0 else { return }
        startInternal(explicitToken: token, onChange: onChange)
    }

    public func stop(ifToken token: UInt64) {
        guard token > 0 else { return }

        stateLock.lock()
        guard activeToken == token else {
            stateLock.unlock()
            return
        }
        let (nextGeneration, genOverflow) = observerGeneration.addingReportingOverflow(1)
        observerGeneration = genOverflow ? UInt64.max : nextGeneration
        let (nextFloor, floorOverflow) = token.addingReportingOverflow(1)
        let candidateFloor = floorOverflow ? UInt64.max : nextFloor
        if candidateFloor > stopFloorToken {
            stopFloorToken = candidateFloor
        }
        activeToken = 0
        monitoring = false
        desiredHandler = nil
        reconcileLocked()
    }

    public func stopAll(invalidatingThrough minInvalidToken: UInt64? = nil) {
        stateLock.lock()
        let (nextGeneration, genOverflow) = observerGeneration.addingReportingOverflow(1)
        observerGeneration = genOverflow ? UInt64.max : nextGeneration
        let candidateToken = max(minInvalidToken ?? 0, activeToken)
        if candidateToken > 0 {
            let (nextFloor, floorOverflow) = candidateToken.addingReportingOverflow(1)
            let candidateFloor = floorOverflow ? UInt64.max : nextFloor
            if candidateFloor > stopFloorToken {
                stopFloorToken = candidateFloor
            }
        }
        activeToken = 0
        monitoring = false
        desiredHandler = nil
        reconcileLocked()
    }

    public func stop() {
        stopAll()
    }

    private func startInternal(
        explicitToken: UInt64?,
        onChange: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void
    ) {
        guard isEncryptedRemoteEnabled else { return }

        stateLock.lock()
        let resolvedToken: UInt64
        if let explicitToken {
            guard explicitToken >= stopFloorToken, explicitToken > activeToken else {
                stateLock.unlock()
                return
            }
            resolvedToken = explicitToken
        } else {
            let (incremented, overflow) = activeToken.addingReportingOverflow(1)
            guard !overflow else {
                stateLock.unlock()
                return
            }
            resolvedToken = max(incremented, max(1, stopFloorToken))
        }
        guard resolvedToken < UInt64.max || stopFloorToken < UInt64.max else {
            stateLock.unlock()
            return
        }
        let (nextGeneration, overflow) = observerGeneration.addingReportingOverflow(1)
        if overflow {
            monitoring = false
            activeToken = 0
            desiredHandler = nil
            reconcileLocked()
            return
        }
        observerGeneration = nextGeneration
        activeToken = resolvedToken
        monitoring = true
        desiredHandler = onChange
        reconcileLocked()
    }

    private func reconcileLocked() {
        guard !reconciling else {
            stateLock.unlock()
            return
        }
        reconciling = true

        while true {
            let converged = appliedGeneration == observerGeneration && appliedMonitoring == monitoring
            if converged {
                reconciling = false
                stateLock.unlock()
                return
            }

            let targetGeneration = observerGeneration
            let targetMonitoring = monitoring
            let targetHandler = desiredHandler

            if targetMonitoring, let handler = targetHandler {
                let shouldStopPrevious = providerRunning
                if shouldStopPrevious {
                    providerRunning = false
                }
                stateLock.unlock()

                if shouldStopPrevious {
                    provider.stop()
                }

                stateLock.lock()
                let stillCurrent = monitoring
                    && observerGeneration == targetGeneration
                    && desiredHandler != nil
                guard stillCurrent else {
                    appliedGeneration = targetGeneration
                    appliedMonitoring = false
                    continue
                }
                providerRunning = true
                stateLock.unlock()

                provider.start { [weak self] snapshot in
                    guard let self else { return }
                    self.stateLock.lock()
                    let active = self.monitoring && self.observerGeneration == targetGeneration
                    if active {
                        self.cachedSnapshot = snapshot
                    }
                    self.stateLock.unlock()
                    if active {
                        handler(snapshot)
                    }
                }

                stateLock.lock()
                appliedGeneration = targetGeneration
                appliedMonitoring = true
            } else {
                let shouldStop = providerRunning
                if shouldStop {
                    providerRunning = false
                }
                stateLock.unlock()

                if shouldStop {
                    provider.stop()
                }

                stateLock.lock()
                appliedGeneration = targetGeneration
                appliedMonitoring = false
            }
        }
    }
}

public enum RemoteRouteKind: String, Codable, Sendable, Equatable {
    case relay
    case cellular
    case lanDirect
}

public enum RemoteChannelKind: String, CaseIterable, Codable, Sendable, Equatable {
    case e2ee
    case webSocket
    case sse
    case liveSurface
}

public enum DeviceTrustState: Sendable, Equatable {
    case trusted(hostId: String, deviceId: String, hostKeyEpoch: UInt64, deviceEpoch: UInt64)
    case revoked(deviceEpoch: UInt64)
}

public enum UserJobState: Sendable, Equatable {
    case idle
    case running(runId: String)
    case done(runId: String)
}

public enum LogicalSessionState: Sendable, Equatable {
    case active(sessionId: String)
    case suspendedForResume
    case terminated
}

public enum PhysicalSocketState: Sendable, Equatable {
    case connected(generation: UInt64, route: RemoteRouteKind)
    case lost
    case closed
}

public enum RemoteDisconnectReason: String, Codable, Sendable, Equatable {
    case transportLost = "transport_lost"
    case deviceRevoked = "device_revoked"
    case userAbort = "user_abort"
}

public struct RemoteDisconnectOutcome: Sendable, Equatable {
    public let reason: RemoteDisconnectReason
    public let preservesDeviceTrust: Bool
    public let preservesBookmarksAndTrust: Bool
    public let shouldInvokeAfAbort: Bool
    public let shouldDisconnectMobileDevicesAndHold: Bool
    public let shouldInvalidateResumeTicket: Bool
    public let shouldCloseActiveChannels: Bool
    public let shouldRequestBookmarkAndSessionWipe: Bool
    public let shouldScheduleBoundedResume: Bool
    public let resumeTicket: ResumeTicket?
    public let deviceEpoch: UInt64
    public let userAbortRequested: Bool

    public init(
        reason: RemoteDisconnectReason,
        preservesDeviceTrust: Bool,
        preservesBookmarksAndTrust: Bool,
        shouldInvokeAfAbort: Bool,
        shouldDisconnectMobileDevicesAndHold: Bool,
        shouldInvalidateResumeTicket: Bool,
        shouldCloseActiveChannels: Bool,
        shouldRequestBookmarkAndSessionWipe: Bool,
        shouldScheduleBoundedResume: Bool,
        resumeTicket: ResumeTicket?,
        deviceEpoch: UInt64,
        userAbortRequested: Bool
    ) {
        self.reason = reason
        self.preservesDeviceTrust = preservesDeviceTrust
        self.preservesBookmarksAndTrust = preservesBookmarksAndTrust
        self.shouldInvokeAfAbort = shouldInvokeAfAbort
        self.shouldDisconnectMobileDevicesAndHold = shouldDisconnectMobileDevicesAndHold
        self.shouldInvalidateResumeTicket = shouldInvalidateResumeTicket
        self.shouldCloseActiveChannels = shouldCloseActiveChannels
        self.shouldRequestBookmarkAndSessionWipe = shouldRequestBookmarkAndSessionWipe
        self.shouldScheduleBoundedResume = shouldScheduleBoundedResume
        self.resumeTicket = resumeTicket
        self.deviceEpoch = deviceEpoch
        self.userAbortRequested = userAbortRequested
    }
}

public final class RemoteContinuityStateMachine: @unchecked Sendable {
    private let lock = NSLock()
    private let resumeTicketStore: ResumeTicketStore
    private let ticketIdGenerator: @Sendable () -> String

    private var _deviceTrust: DeviceTrustState
    private var _userJob: UserJobState
    private var _logicalSession: LogicalSessionState
    private var _physicalSocket: PhysicalSocketState
    private var _deviceEpoch: UInt64
    private var _permissionEpoch: UInt64
    private var _transportEpoch: UInt64
    private var _activeChannels: Set<RemoteChannelKind>
    private var _bookmarksPreserved: Bool
    private var _userAbortRequested: Bool

    fileprivate struct TrustBindingSnapshot: Equatable {
        let hostId: String
        let deviceId: String
        let hostKeyEpoch: UInt64
        let deviceEpoch: UInt64
        let permissionEpoch: UInt64
        let transportEpoch: UInt64
        let physicalSocket: PhysicalSocketState
        let logicalSession: LogicalSessionState
    }

    public init(
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64 = 1,
        permissionEpoch: UInt64 = 1,
        resumeTicketStore: ResumeTicketStore = ResumeTicketStore(),
        ticketIdGenerator: @escaping @Sendable () -> String = { UUID().uuidString }
    ) {
        self.resumeTicketStore = resumeTicketStore
        self.ticketIdGenerator = ticketIdGenerator
        self._deviceTrust = .trusted(
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch
        )
        self._userJob = .idle
        self._logicalSession = .suspendedForResume
        self._physicalSocket = .closed
        self._deviceEpoch = deviceEpoch
        self._permissionEpoch = permissionEpoch
        self._transportEpoch = 0
        self._activeChannels = []
        self._bookmarksPreserved = true
        self._userAbortRequested = false
    }

    public var deviceTrust: DeviceTrustState {
        lock.lock()
        defer { lock.unlock() }
        return _deviceTrust
    }

    public var isTrusted: Bool {
        lock.lock()
        defer { lock.unlock() }
        if case .trusted = _deviceTrust {
            return true
        }
        return false
    }

    public var userJob: UserJobState {
        lock.lock()
        defer { lock.unlock() }
        return _userJob
    }

    public var logicalSession: LogicalSessionState {
        lock.lock()
        defer { lock.unlock() }
        return _logicalSession
    }

    public var physicalSocket: PhysicalSocketState {
        lock.lock()
        defer { lock.unlock() }
        return _physicalSocket
    }

    public var deviceEpoch: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return _deviceEpoch
    }

    public var permissionEpoch: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return _permissionEpoch
    }

    public var transportEpoch: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return _transportEpoch
    }

    public var activeChannels: Set<RemoteChannelKind> {
        lock.lock()
        defer { lock.unlock() }
        return _activeChannels
    }

    public var bookmarksPreserved: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _bookmarksPreserved
    }

    public var userAbortRequested: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _userAbortRequested
    }

    public func markUserJobRunning(runId: String) {
        lock.lock()
        defer { lock.unlock() }
        guard case .trusted = _deviceTrust else { return }
        _userJob = .running(runId: runId)
        _userAbortRequested = false
    }

    public func markUserJobDone(runId: String) {
        lock.lock()
        defer { lock.unlock() }
        guard case .trusted = _deviceTrust else { return }
        _userJob = .done(runId: runId)
        _userAbortRequested = false
    }

    public func markLogicalSessionActive(sessionId: String) {
        lock.lock()
        defer { lock.unlock() }
        markLogicalSessionActiveLocked(sessionId: sessionId)
    }

    public func markSocketConnected(generation: UInt64, route: RemoteRouteKind) {
        lock.lock()
        defer { lock.unlock() }
        markSocketConnectedLocked(generation: generation, route: route)
    }

    public func openChannel(_ channel: RemoteChannelKind) {
        lock.lock()
        defer { lock.unlock() }
        guard case .trusted = _deviceTrust else { return }
        _activeChannels.insert(channel)
    }

    public func currentTrustBinding() -> (
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64,
        transportEpoch: UInt64,
        physicalSocket: PhysicalSocketState
    )? {
        lock.lock()
        defer { lock.unlock() }
        guard let snapshot = trustBindingSnapshotLocked() else {
            return nil
        }
        return (
            hostId: snapshot.hostId,
            deviceId: snapshot.deviceId,
            hostKeyEpoch: snapshot.hostKeyEpoch,
            deviceEpoch: snapshot.deviceEpoch,
            permissionEpoch: snapshot.permissionEpoch,
            transportEpoch: snapshot.transportEpoch,
            physicalSocket: snapshot.physicalSocket
        )
    }

    fileprivate func withTrustLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    fileprivate func trustBindingSnapshotLocked() -> TrustBindingSnapshot? {
        guard case let .trusted(hostId, deviceId, hostKeyEpoch, deviceEpoch) = _deviceTrust else {
            return nil
        }
        return TrustBindingSnapshot(
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch,
            permissionEpoch: _permissionEpoch,
            transportEpoch: _transportEpoch,
            physicalSocket: _physicalSocket,
            logicalSession: _logicalSession
        )
    }

    fileprivate func markLogicalSessionActiveLocked(sessionId: String) {
        guard case .trusted = _deviceTrust else { return }
        _logicalSession = .active(sessionId: sessionId)
    }

    fileprivate func markSocketConnectedLocked(generation: UInt64, route: RemoteRouteKind) {
        guard case .trusted = _deviceTrust else { return }
        _physicalSocket = .connected(generation: generation, route: route)
    }

    fileprivate func permissionEpochLocked() -> UInt64 {
        _permissionEpoch
    }

    fileprivate func nextTicketId() -> String {
        ticketIdGenerator()
    }

    fileprivate func updateHostKeyEpoch(_ newEpoch: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        updateHostKeyEpochLocked(newEpoch)
    }

    fileprivate func updateHostKeyEpochLocked(_ newEpoch: UInt64) {
        guard case let .trusted(hostId, deviceId, currentEpoch, deviceEpoch) = _deviceTrust,
              newEpoch > currentEpoch else { return }
        _deviceTrust = .trusted(
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: newEpoch,
            deviceEpoch: deviceEpoch
        )
        incrementTransportEpochLocked()
        _physicalSocket = .lost
        if case .active = _logicalSession {
            _logicalSession = .suspendedForResume
        }
        _activeChannels.removeAll()
        resumeTicketStore.revokeAll()
    }

    public func updatePermissionEpoch(_ newEpoch: UInt64) {
        lock.lock()
        defer { lock.unlock() }
        updatePermissionEpochLocked(newEpoch)
    }

    fileprivate func updatePermissionEpochLocked(_ newEpoch: UInt64) {
        guard case .trusted = _deviceTrust,
              newEpoch > _permissionEpoch else { return }
        _permissionEpoch = newEpoch
    }

    private func incrementTransportEpochLocked() {
        let (nextEpoch, overflow) = _transportEpoch.addingReportingOverflow(1)
        _transportEpoch = overflow ? UInt64.max : nextEpoch
    }

    fileprivate struct TransportLostPreSnapshot: Equatable {
        let hostId: String
        let deviceId: String
        let hostKeyEpoch: UInt64
        let deviceEpoch: UInt64
        let transportEpoch: UInt64
        let physicalSocket: PhysicalSocketState
    }

    fileprivate func transportLostPreSnapshotLocked() -> TransportLostPreSnapshot? {
        guard case let .trusted(hostId, deviceId, hostKeyEpoch, deviceEpoch) = _deviceTrust else {
            return nil
        }
        return TransportLostPreSnapshot(
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch,
            transportEpoch: _transportEpoch,
            physicalSocket: _physicalSocket
        )
    }

    fileprivate func revokedTransportLostOutcomeLocked() -> RemoteDisconnectOutcome {
        RemoteDisconnectOutcome(
            reason: .transportLost,
            preservesDeviceTrust: false,
            preservesBookmarksAndTrust: false,
            shouldInvokeAfAbort: false,
            shouldDisconnectMobileDevicesAndHold: false,
            shouldInvalidateResumeTicket: false,
            shouldCloseActiveChannels: false,
            shouldRequestBookmarkAndSessionWipe: false,
            shouldScheduleBoundedResume: false,
            resumeTicket: nil,
            deviceEpoch: _deviceEpoch,
            userAbortRequested: _userAbortRequested
        )
    }

    fileprivate func driftedTransportLostOutcomeLocked() -> RemoteDisconnectOutcome {
        RemoteDisconnectOutcome(
            reason: .transportLost,
            preservesDeviceTrust: true,
            preservesBookmarksAndTrust: _bookmarksPreserved,
            shouldInvokeAfAbort: false,
            shouldDisconnectMobileDevicesAndHold: false,
            shouldInvalidateResumeTicket: false,
            shouldCloseActiveChannels: false,
            shouldRequestBookmarkAndSessionWipe: false,
            shouldScheduleBoundedResume: false,
            resumeTicket: nil,
            deviceEpoch: _deviceEpoch,
            userAbortRequested: _userAbortRequested
        )
    }

    fileprivate func commitTransportLostLocked(
        nowMs: Int64,
        preSnapshot: TransportLostPreSnapshot,
        preGeneratedTicketId: String
    ) -> (outcome: RemoteDisconnectOutcome, committed: Bool) {
        guard case let .trusted(hostId, deviceId, hostKeyEpoch, currentDeviceEpoch) = _deviceTrust else {
            return (revokedTransportLostOutcomeLocked(), false)
        }
        guard hostId == preSnapshot.hostId,
              deviceId == preSnapshot.deviceId,
              hostKeyEpoch == preSnapshot.hostKeyEpoch,
              currentDeviceEpoch == preSnapshot.deviceEpoch,
              _transportEpoch == preSnapshot.transportEpoch,
              _physicalSocket == preSnapshot.physicalSocket else {
            return (driftedTransportLostOutcomeLocked(), false)
        }
        incrementTransportEpochLocked()
        _physicalSocket = .lost
        if case .active = _logicalSession {
            _logicalSession = .suspendedForResume
        }
        let ticket = try? resumeTicketStore.issue(
            ticketId: preGeneratedTicketId,
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: currentDeviceEpoch,
            permissionEpoch: _permissionEpoch,
            issuedAtMs: nowMs,
            ttlMs: ResumeTicketStore.maxResumeTicketTtlMs
        )
        let outcome = RemoteDisconnectOutcome(
            reason: .transportLost,
            preservesDeviceTrust: true,
            preservesBookmarksAndTrust: _bookmarksPreserved,
            shouldInvokeAfAbort: false,
            shouldDisconnectMobileDevicesAndHold: false,
            shouldInvalidateResumeTicket: false,
            shouldCloseActiveChannels: false,
            shouldRequestBookmarkAndSessionWipe: false,
            shouldScheduleBoundedResume: ticket != nil,
            resumeTicket: ticket,
            deviceEpoch: _deviceEpoch,
            userAbortRequested: _userAbortRequested
        )
        return (outcome, true)
    }

    public func handleDisconnect(
        _ reason: RemoteDisconnectReason,
        nowMs: Int64
    ) -> RemoteDisconnectOutcome {
        switch reason {
        case .transportLost:
            lock.lock()
            guard let preSnapshot = transportLostPreSnapshotLocked() else {
                let outcome = revokedTransportLostOutcomeLocked()
                lock.unlock()
                return outcome
            }
            lock.unlock()

            let ticketId = ticketIdGenerator()

            lock.lock()
            defer { lock.unlock() }
            return commitTransportLostLocked(
                nowMs: nowMs,
                preSnapshot: preSnapshot,
                preGeneratedTicketId: ticketId
            ).outcome

        case .deviceRevoked:
            lock.lock()
            defer { lock.unlock() }
            let (nextEpoch, overflow) = _deviceEpoch.addingReportingOverflow(1)
            _deviceEpoch = overflow ? UInt64.max : nextEpoch
            incrementTransportEpochLocked()
            _deviceTrust = .revoked(deviceEpoch: _deviceEpoch)
            _logicalSession = .terminated
            _physicalSocket = .closed
            _activeChannels.removeAll()
            _bookmarksPreserved = false
            resumeTicketStore.revokeAll()
            return RemoteDisconnectOutcome(
                reason: .deviceRevoked,
                preservesDeviceTrust: false,
                preservesBookmarksAndTrust: false,
                shouldInvokeAfAbort: false,
                shouldDisconnectMobileDevicesAndHold: true,
                shouldInvalidateResumeTicket: true,
                shouldCloseActiveChannels: true,
                shouldRequestBookmarkAndSessionWipe: true,
                shouldScheduleBoundedResume: false,
                resumeTicket: nil,
                deviceEpoch: _deviceEpoch,
                userAbortRequested: _userAbortRequested
            )

        case .userAbort:
            lock.lock()
            defer { lock.unlock() }
            guard case .trusted = _deviceTrust else {
                return RemoteDisconnectOutcome(
                    reason: .userAbort,
                    preservesDeviceTrust: false,
                    preservesBookmarksAndTrust: false,
                    shouldInvokeAfAbort: false,
                    shouldDisconnectMobileDevicesAndHold: false,
                    shouldInvalidateResumeTicket: false,
                    shouldCloseActiveChannels: false,
                    shouldRequestBookmarkAndSessionWipe: false,
                    shouldScheduleBoundedResume: false,
                    resumeTicket: nil,
                    deviceEpoch: _deviceEpoch,
                    userAbortRequested: _userAbortRequested
                )
            }
            _userAbortRequested = true
            return RemoteDisconnectOutcome(
                reason: .userAbort,
                preservesDeviceTrust: true,
                preservesBookmarksAndTrust: _bookmarksPreserved,
                shouldInvokeAfAbort: true,
                shouldDisconnectMobileDevicesAndHold: false,
                shouldInvalidateResumeTicket: false,
                shouldCloseActiveChannels: false,
                shouldRequestBookmarkAndSessionWipe: false,
                shouldScheduleBoundedResume: false,
                resumeTicket: nil,
                deviceEpoch: _deviceEpoch,
                userAbortRequested: true
            )
        }
    }
}

public enum HostKeyRotationRole: String, Sendable, Equatable {
    case old
    case new

    fileprivate var tagBytes: Data {
        switch self {
        case .old:
            return Data("old\0".utf8)
        case .new:
            return Data("new\0".utf8)
        }
    }
}

public struct PinnedHostKey: Codable, Sendable, Equatable {
    public let hostId: String
    public let hostIdentityPublicKeyHex: String
    public let hostNoisePublicKeyHex: String
    public let hostKeyEpoch: UInt64

    public init(
        hostId: String,
        hostIdentityPublicKeyHex: String,
        hostNoisePublicKeyHex: String,
        hostKeyEpoch: UInt64
    ) {
        self.hostId = hostId
        self.hostIdentityPublicKeyHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(hostIdentityPublicKeyHex)
            ?? hostIdentityPublicKeyHex.lowercased()
        self.hostNoisePublicKeyHex = hostNoisePublicKeyHex.lowercased()
        self.hostKeyEpoch = hostKeyEpoch
    }

    private enum CodingKeys: String, CodingKey {
        case hostId
        case hostIdentityPublicKeyHex
        case hostNoisePublicKeyHex
        case hostKeyEpoch
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let hostId = try container.decode(String.self, forKey: .hostId)
        guard RemoteKeyEncoding.isValidRemoteIdentifier(hostId) else {
            throw DecodingError.dataCorruptedError(
                forKey: .hostId,
                in: container,
                debugDescription: "Invalid hostId"
            )
        }
        let hostKeyEpoch = try container.decode(UInt64.self, forKey: .hostKeyEpoch)
        guard hostKeyEpoch > 0 else {
            throw DecodingError.dataCorruptedError(
                forKey: .hostKeyEpoch,
                in: container,
                debugDescription: "Invalid hostKeyEpoch"
            )
        }
        let rawIdentityHex = try container.decode(String.self, forKey: .hostIdentityPublicKeyHex)
        guard let canonicalIdentityHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(rawIdentityHex) else {
            throw DecodingError.dataCorruptedError(
                forKey: .hostIdentityPublicKeyHex,
                in: container,
                debugDescription: "Invalid P-256 public key"
            )
        }
        let rawNoiseHex = try container.decode(String.self, forKey: .hostNoisePublicKeyHex)
        guard let canonicalNoiseHex = RemoteKeyEncoding.canonicalizeNoisePublicKeyHex(rawNoiseHex) else {
            throw DecodingError.dataCorruptedError(
                forKey: .hostNoisePublicKeyHex,
                in: container,
                debugDescription: "Invalid X25519 noise public key"
            )
        }
        self.hostId = hostId
        self.hostIdentityPublicKeyHex = canonicalIdentityHex
        self.hostNoisePublicKeyHex = canonicalNoiseHex
        self.hostKeyEpoch = hostKeyEpoch
    }
}

public struct HostKeyRotationProof: Codable, Sendable, Equatable {
    public static let expectedProtocolVersion: UInt8 = 1
    private static let domainBytes = Data("nara-remote-host-rotate-v1\0".utf8)

    public let protocolVersion: UInt8
    public let hostId: String
    public let prevHostIdentityPublicKeyHex: String
    public let newHostIdentityPublicKeyHex: String
    public let newHostNoisePublicKeyHex: String
    public let prevEpoch: UInt64
    public let newEpoch: UInt64
    public let issuedAtMs: UInt64
    public let previousKeySignature: Data
    public let newKeySignature: Data

    public init(
        protocolVersion: UInt8 = expectedProtocolVersion,
        hostId: String,
        prevHostIdentityPublicKeyHex: String,
        newHostIdentityPublicKeyHex: String,
        newHostNoisePublicKeyHex: String,
        prevEpoch: UInt64,
        newEpoch: UInt64,
        issuedAtMs: UInt64,
        previousKeySignature: Data,
        newKeySignature: Data
    ) {
        self.protocolVersion = protocolVersion
        self.hostId = hostId
        self.prevHostIdentityPublicKeyHex = prevHostIdentityPublicKeyHex.lowercased()
        self.newHostIdentityPublicKeyHex = newHostIdentityPublicKeyHex.lowercased()
        self.newHostNoisePublicKeyHex = newHostNoisePublicKeyHex.lowercased()
        self.prevEpoch = prevEpoch
        self.newEpoch = newEpoch
        self.issuedAtMs = issuedAtMs
        self.previousKeySignature = previousKeySignature
        self.newKeySignature = newKeySignature
    }

    private enum CodingKeys: String, CodingKey {
        case protocolVersion
        case hostId
        case prevHostIdentityPublicKeyHex
        case newHostIdentityPublicKeyHex
        case newHostNoisePublicKeyHex
        case prevEpoch
        case newEpoch
        case issuedAtMs
        case previousKeySignature
        case newKeySignature
    }

    public init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        let protocolVersion = try container.decode(UInt8.self, forKey: .protocolVersion)
        let hostId = try container.decode(String.self, forKey: .hostId)
        let prevHex = try container.decode(String.self, forKey: .prevHostIdentityPublicKeyHex)
        let newHex = try container.decode(String.self, forKey: .newHostIdentityPublicKeyHex)
        let noiseHex = try container.decode(String.self, forKey: .newHostNoisePublicKeyHex)
        let prevEpoch = try container.decode(UInt64.self, forKey: .prevEpoch)
        let newEpoch = try container.decode(UInt64.self, forKey: .newEpoch)
        let issuedAtMs = try container.decode(UInt64.self, forKey: .issuedAtMs)
        let previousKeySignature = try container.decode(Data.self, forKey: .previousKeySignature)
        let newKeySignature = try container.decode(Data.self, forKey: .newKeySignature)

        self.init(
            protocolVersion: protocolVersion,
            hostId: hostId,
            prevHostIdentityPublicKeyHex: prevHex,
            newHostIdentityPublicKeyHex: newHex,
            newHostNoisePublicKeyHex: noiseHex,
            prevEpoch: prevEpoch,
            newEpoch: newEpoch,
            issuedAtMs: issuedAtMs,
            previousKeySignature: previousKeySignature,
            newKeySignature: newKeySignature
        )
    }

    public static func signingPayload(
        protocolVersion: UInt8 = expectedProtocolVersion,
        hostId: String,
        prevHostIdentityPublicKey: Data,
        newHostIdentityPublicKey: Data,
        newHostNoisePublicKey: Data,
        prevEpoch: UInt64,
        newEpoch: UInt64,
        issuedAtMs: UInt64,
        role: HostKeyRotationRole
    ) -> Data? {
        guard RemoteKeyEncoding.isValidRemoteIdentifier(hostId),
              let canonicalPrev = RemoteKeyEncoding.canonicalizeP256PublicKey(prevHostIdentityPublicKey),
              let canonicalNew = RemoteKeyEncoding.canonicalizeP256PublicKey(newHostIdentityPublicKey),
              RemoteKeyEncoding.isValidNoisePublicKey(newHostNoisePublicKey),
              let hostIdBytes = Optional(Data(hostId.utf8)),
              let hostIdLen = UInt16(exactly: hostIdBytes.count) else {
            return nil
        }

        var data = Data()
        data.reserveCapacity(280)
        data.append(domainBytes)
        data.append(role.tagBytes)
        data.append(protocolVersion)
        var hostIdLenBE = hostIdLen.bigEndian
        withUnsafeBytes(of: &hostIdLenBE) { data.append(contentsOf: $0) }
        data.append(hostIdBytes)
        var prevBE = prevEpoch.bigEndian
        var nextBE = newEpoch.bigEndian
        withUnsafeBytes(of: &prevBE) { data.append(contentsOf: $0) }
        withUnsafeBytes(of: &nextBE) { data.append(contentsOf: $0) }
        data.append(canonicalPrev)
        data.append(canonicalNew)
        data.append(newHostNoisePublicKey)
        var issuedBE = issuedAtMs.bigEndian
        withUnsafeBytes(of: &issuedBE) { data.append(contentsOf: $0) }
        return data
    }
}

public protocol DualSignatureVerifier: Sendable {
    func verifyDualSignature(proof: HostKeyRotationProof, currentEpoch: UInt64) -> Bool
}

public struct CryptoKitP256DualSignatureVerifier: DualSignatureVerifier {
    public init() {}

    public func verifyDualSignature(proof: HostKeyRotationProof, currentEpoch: UInt64) -> Bool {
        let (expectedNextEpoch, overflow) = currentEpoch.addingReportingOverflow(1)
        guard !overflow,
              proof.protocolVersion == HostKeyRotationProof.expectedProtocolVersion,
              proof.prevEpoch == currentEpoch,
              proof.newEpoch == expectedNextEpoch,
              proof.previousKeySignature.count == 64,
              proof.newKeySignature.count == 64,
              let prevRaw = Data(hexString: proof.prevHostIdentityPublicKeyHex),
              let newRaw = Data(hexString: proof.newHostIdentityPublicKeyHex),
              let noiseBytes = Data(hexString: proof.newHostNoisePublicKeyHex),
              let canonicalPrev = RemoteKeyEncoding.canonicalizeP256PublicKey(prevRaw),
              let canonicalNew = RemoteKeyEncoding.canonicalizeP256PublicKey(newRaw),
              RemoteKeyEncoding.isValidNoisePublicKey(noiseBytes),
              let prevKey = try? P256.Signing.PublicKey(x963Representation: canonicalPrev),
              let newKey = try? P256.Signing.PublicKey(x963Representation: canonicalNew),
              let prevSignature = try? P256.Signing.ECDSASignature(rawRepresentation: proof.previousKeySignature),
              let newSignature = try? P256.Signing.ECDSASignature(rawRepresentation: proof.newKeySignature),
              let prevPayload = HostKeyRotationProof.signingPayload(
                protocolVersion: proof.protocolVersion,
                hostId: proof.hostId,
                prevHostIdentityPublicKey: canonicalPrev,
                newHostIdentityPublicKey: canonicalNew,
                newHostNoisePublicKey: noiseBytes,
                prevEpoch: proof.prevEpoch,
                newEpoch: proof.newEpoch,
                issuedAtMs: proof.issuedAtMs,
                role: .old
              ),
              let newPayload = HostKeyRotationProof.signingPayload(
                protocolVersion: proof.protocolVersion,
                hostId: proof.hostId,
                prevHostIdentityPublicKey: canonicalPrev,
                newHostIdentityPublicKey: canonicalNew,
                newHostNoisePublicKey: noiseBytes,
                prevEpoch: proof.prevEpoch,
                newEpoch: proof.newEpoch,
                issuedAtMs: proof.issuedAtMs,
                role: .new
              ) else {
            return false
        }

        return prevKey.isValidSignature(prevSignature, for: prevPayload)
            && newKey.isValidSignature(newSignature, for: newPayload)
    }
}

public struct HostKeyPinMismatch: Error, Sendable, Equatable {
    public let hostId: String
    public let pinnedEpoch: UInt64

    public init(hostId: String, pinnedEpoch: UInt64) {
        self.hostId = hostId
        self.pinnedEpoch = pinnedEpoch
    }
}

public enum HostKeyPinError: Error, Sendable, Equatable {
    case hostNotPinned(hostId: String)
    case hostIdMismatch(expected: String, provided: String)
    case invalidHostId
    case invalidEpoch
    case invalidProtocolVersion(UInt8)
    case invalidPublicKeyEncoding
    case invalidNoisePublicKey
    case nonMonotonicEpoch(current: UInt64, proposed: UInt64)
    case previousEpochMismatch(current: UInt64, provided: UInt64)
    case previousKeyMismatch(hostId: String)
    case unchangedHostKey(hostId: String)
    case invalidDualSignature(hostId: String)
}

public final class HostKeyPinStore: @unchecked Sendable {
    private let lock = NSLock()
    private let verifier: any DualSignatureVerifier
    private var pins: [String: PinnedHostKey] = [:]

    public init(verifier: any DualSignatureVerifier = CryptoKitP256DualSignatureVerifier()) {
        self.verifier = verifier
    }

    public func pinInitialHostKey(
        hostId: String,
        hostIdentityPublicKeyHex: String,
        hostNoisePublicKeyHex: String,
        hostKeyEpoch: UInt64
    ) throws {
        guard RemoteKeyEncoding.isValidRemoteIdentifier(hostId) else {
            throw HostKeyPinError.invalidHostId
        }
        guard hostKeyEpoch > 0 else {
            throw HostKeyPinError.invalidEpoch
        }
        guard let canonicalIdentityHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(hostIdentityPublicKeyHex) else {
            throw HostKeyPinError.invalidPublicKeyEncoding
        }
        guard let canonicalNoiseHex = RemoteKeyEncoding.canonicalizeNoisePublicKeyHex(hostNoisePublicKeyHex) else {
            throw HostKeyPinError.invalidNoisePublicKey
        }

        lock.lock()
        defer { lock.unlock() }

        if let existing = pins[hostId] {
            if existing.hostIdentityPublicKeyHex == canonicalIdentityHex
                && existing.hostNoisePublicKeyHex == canonicalNoiseHex
                && existing.hostKeyEpoch == hostKeyEpoch {
                return
            }
            throw HostKeyPinMismatch(hostId: hostId, pinnedEpoch: existing.hostKeyEpoch)
        }

        pins[hostId] = PinnedHostKey(
            hostId: hostId,
            hostIdentityPublicKeyHex: canonicalIdentityHex,
            hostNoisePublicKeyHex: canonicalNoiseHex,
            hostKeyEpoch: hostKeyEpoch
        )
    }

    public func pinnedKey(for hostId: String) -> PinnedHostKey? {
        lock.lock()
        defer { lock.unlock() }
        return pinnedKeyLocked(for: hostId)
    }

    fileprivate func withPinLock<T>(_ body: () throws -> T) rethrows -> T {
        lock.lock()
        defer { lock.unlock() }
        return try body()
    }

    fileprivate func pinnedKeyLocked(for hostId: String) -> PinnedHostKey? {
        pins[hostId]
    }

    public func verifyHostConnection(
        hostId: String,
        presentedIdentityPublicKeyHex: String,
        presentedNoisePublicKeyHex: String,
        presentedEpoch: UInt64
    ) throws {
        lock.lock()
        let current = pins[hostId]
        lock.unlock()

        guard let current else {
            throw HostKeyPinError.hostNotPinned(hostId: hostId)
        }

        guard let canonicalIdentityHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(presentedIdentityPublicKeyHex),
              let canonicalNoiseHex = RemoteKeyEncoding.canonicalizeNoisePublicKeyHex(presentedNoisePublicKeyHex),
              canonicalIdentityHex == current.hostIdentityPublicKeyHex,
              canonicalNoiseHex == current.hostNoisePublicKeyHex,
              presentedEpoch == current.hostKeyEpoch else {
            throw HostKeyPinMismatch(hostId: hostId, pinnedEpoch: current.hostKeyEpoch)
        }
    }

    internal struct PreparedRotation {
        let canonicalNewHex: String
        let canonicalNewNoiseHex: String
    }

    internal func prepareRotation(
        _ proof: HostKeyRotationProof,
        against current: PinnedHostKey
    ) throws -> PreparedRotation {
        guard proof.protocolVersion == HostKeyRotationProof.expectedProtocolVersion else {
            throw HostKeyPinError.invalidProtocolVersion(proof.protocolVersion)
        }

        guard proof.prevEpoch >= current.hostKeyEpoch, proof.newEpoch > current.hostKeyEpoch else {
            throw HostKeyPinError.nonMonotonicEpoch(
                current: current.hostKeyEpoch,
                proposed: proof.newEpoch
            )
        }

        guard proof.prevEpoch == current.hostKeyEpoch else {
            throw HostKeyPinError.previousEpochMismatch(
                current: current.hostKeyEpoch,
                provided: proof.prevEpoch
            )
        }

        let (expectedNextEpoch, overflow) = current.hostKeyEpoch.addingReportingOverflow(1)
        guard !overflow, proof.newEpoch == expectedNextEpoch else {
            throw HostKeyPinError.nonMonotonicEpoch(
                current: current.hostKeyEpoch,
                proposed: proof.newEpoch
            )
        }

        guard let canonicalPrevHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(proof.prevHostIdentityPublicKeyHex),
              let canonicalNewHex = RemoteKeyEncoding.canonicalizeP256PublicKeyHex(proof.newHostIdentityPublicKeyHex) else {
            throw HostKeyPinError.invalidPublicKeyEncoding
        }

        guard let canonicalNewNoiseHex = RemoteKeyEncoding.canonicalizeNoisePublicKeyHex(proof.newHostNoisePublicKeyHex) else {
            throw HostKeyPinError.invalidNoisePublicKey
        }

        guard canonicalPrevHex == current.hostIdentityPublicKeyHex else {
            throw HostKeyPinError.previousKeyMismatch(hostId: proof.hostId)
        }

        guard canonicalNewHex != current.hostIdentityPublicKeyHex else {
            throw HostKeyPinError.unchangedHostKey(hostId: proof.hostId)
        }

        return PreparedRotation(
            canonicalNewHex: canonicalNewHex,
            canonicalNewNoiseHex: canonicalNewNoiseHex
        )
    }

    internal func verifyRotationSignature(
        proof: HostKeyRotationProof,
        currentEpoch: UInt64
    ) -> Bool {
        verifier.verifyDualSignature(proof: proof, currentEpoch: currentEpoch)
    }

    internal func commitPreparedRotationLocked(
        hostId: String,
        prepared: PreparedRotation,
        newEpoch: UInt64
    ) -> PinnedHostKey {
        let updated = PinnedHostKey(
            hostId: hostId,
            hostIdentityPublicKeyHex: prepared.canonicalNewHex,
            hostNoisePublicKeyHex: prepared.canonicalNewNoiseHex,
            hostKeyEpoch: newEpoch
        )
        pins[hostId] = updated
        return updated
    }

    @discardableResult
    public func applyRotation(_ proof: HostKeyRotationProof) throws -> PinnedHostKey {
        lock.lock()
        let current = pins[proof.hostId]
        lock.unlock()

        guard let current else {
            throw HostKeyPinError.hostNotPinned(hostId: proof.hostId)
        }

        let prepared = try prepareRotation(proof, against: current)

        guard verifyRotationSignature(proof: proof, currentEpoch: current.hostKeyEpoch) else {
            throw HostKeyPinError.invalidDualSignature(hostId: proof.hostId)
        }

        lock.lock()
        defer { lock.unlock() }

        guard let liveCurrent = pins[proof.hostId] else {
            throw HostKeyPinError.hostNotPinned(hostId: proof.hostId)
        }

        guard liveCurrent == current else {
            if proof.prevEpoch != liveCurrent.hostKeyEpoch {
                throw HostKeyPinError.previousEpochMismatch(
                    current: liveCurrent.hostKeyEpoch,
                    provided: proof.prevEpoch
                )
            }
            throw HostKeyPinError.previousKeyMismatch(hostId: proof.hostId)
        }

        return commitPreparedRotationLocked(
            hostId: proof.hostId,
            prepared: prepared,
            newEpoch: proof.newEpoch
        )
    }
}

public struct LanCandidateEvaluation: Sendable, Equatable {
    public let ssid: String?
    public let verifiedHostKeyMatchesPin: Bool
    public let candidateAuthenticated: Bool
    public let observedAtMs: Int64
    public let expectedHostKeyEpoch: UInt64?
    public let expectedDeviceEpoch: UInt64?
    public let expectedPermissionEpoch: UInt64?
    public let expectedPinnedHostKey: PinnedHostKey?

    public init(
        ssid: String?,
        verifiedHostKeyMatchesPin: Bool,
        candidateAuthenticated: Bool = false,
        observedAtMs: Int64,
        expectedHostKeyEpoch: UInt64? = nil,
        expectedDeviceEpoch: UInt64? = nil,
        expectedPermissionEpoch: UInt64? = nil,
        expectedPinnedHostKey: PinnedHostKey? = nil
    ) {
        self.ssid = ssid
        self.verifiedHostKeyMatchesPin = verifiedHostKeyMatchesPin
        self.candidateAuthenticated = candidateAuthenticated
        self.observedAtMs = observedAtMs
        self.expectedHostKeyEpoch = expectedHostKeyEpoch
        self.expectedDeviceEpoch = expectedDeviceEpoch
        self.expectedPermissionEpoch = expectedPermissionEpoch
        self.expectedPinnedHostKey = expectedPinnedHostKey
    }
}

public enum RemoteContinuityError: Error, Sendable, Equatable {
    case encryptedRemoteDisabled
}

public enum RouteHoldReason: Sendable, Equatable {
    case encryptedRemoteDisabled
    case hostKeyUnverified
    case insufficientLanDwell(elapsedMs: Int64, requiredMs: Int64)
    case candidateNotAuthenticated
    case alreadyOnLanDirect
    case deviceRevoked
    case generationExhausted
}

public enum RoutePromotionDecision: Sendable, Equatable {
    case promotedToLan(generation: UInt64, dwellMs: Int64)
    case cutoverToRelay(generation: UInt64)
    case cutoverToCellular(generation: UInt64)
    case holdingCurrentRoute(reason: RouteHoldReason)
}

public enum RouteWriteError: Error, Sendable, Equatable {
    case encryptedRemoteDisabled
    case staleConnectionGeneration(provided: UInt64, active: UInt64)
    case futureConnectionGeneration(provided: UInt64, active: UInt64)
    case deviceRevoked
    case zeroRttNotAllowed
    case lanRouteRejected(reason: RouteHoldReason)
    case routeRejected(reason: RouteHoldReason)
}

internal final class MonotonicHighWaterClock: @unchecked Sendable {
    private let lock = NSLock()
    private var highWater: Int64?

    init(initialMs: Int64? = nil) {
        self.highWater = initialMs
    }

    var currentHighWaterMs: Int64? {
        lock.lock()
        defer { lock.unlock() }
        return highWater
    }

    @discardableResult
    func advanceIfGreater(_ nowMs: Int64) -> Int64 {
        lock.lock()
        defer { lock.unlock() }
        if let existing = highWater, nowMs < existing {
            return existing
        }
        highWater = nowMs
        return nowMs
    }

    func observe(_ nowMs: Int64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        if let existing = highWater, nowMs < existing {
            return true
        }
        highWater = nowMs
        return false
    }

    func observeAndReturnHighWater(_ nowMs: Int64) -> Int64? {
        lock.lock()
        defer { lock.unlock() }
        if let existing = highWater, nowMs < existing {
            return existing
        }
        highWater = nowMs
        return nil
    }
}

public enum RekeyTriggerReason: String, Codable, Sendable, Equatable, Hashable {
    case sessionAgeExceeded
    case inboundBytesExceeded
    case outboundBytesExceeded
    case clockRollbackDetected
}

public struct RekeyStatus: Sendable, Equatable {
    public let isRekeyRequired: Bool
    public let reasons: Set<RekeyTriggerReason>

    public init(isRekeyRequired: Bool, reasons: Set<RekeyTriggerReason>) {
        self.isRekeyRequired = isRekeyRequired
        self.reasons = reasons
    }
}

public final class RemoteRouteController: @unchecked Sendable {
    public static let requiredLanDwellMs: Int64 = 2_000
    public static let rekeyMaxSessionAgeMs: Int64 = 30 * 60 * 1_000
    public static let rekeyMaxDirectionalBytes: UInt64 = 1_073_741_824

    private let lock: NSRecursiveLock
    private let highWaterClock: MonotonicHighWaterClock
    private var _activeRoute: RemoteRouteKind
    private var _activeGeneration: UInt64
    private var _isRevoked = false
    private var lanStableSinceMs: Int64?
    private var lanCandidateSsid: String?
    private var sessionEstablishedAtMs: Int64
    private var clockRollbackDetected = false
    private var inboundBytes: UInt64 = 0
    private var outboundBytes: UInt64 = 0

    public convenience init(
        initialRoute: RemoteRouteKind = .relay,
        initialGeneration: UInt64 = 1,
        sessionEstablishedAtMs: Int64 = 0
    ) {
        self.init(
            initialRoute: initialRoute,
            initialGeneration: initialGeneration,
            sessionEstablishedAtMs: sessionEstablishedAtMs,
            lock: NSRecursiveLock(),
            highWaterClock: MonotonicHighWaterClock(initialMs: sessionEstablishedAtMs)
        )
    }

    internal init(
        initialRoute: RemoteRouteKind,
        initialGeneration: UInt64,
        sessionEstablishedAtMs: Int64,
        lock: NSRecursiveLock,
        highWaterClock: MonotonicHighWaterClock
    ) {
        self.lock = lock
        self.highWaterClock = highWaterClock
        self._activeRoute = initialRoute
        self._activeGeneration = initialGeneration
        self.sessionEstablishedAtMs = sessionEstablishedAtMs
    }

    public var activeRoute: RemoteRouteKind {
        lock.lock()
        defer { lock.unlock() }
        return _activeRoute
    }

    public var activeGeneration: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return _activeGeneration
    }

    internal var activeGenerationAssumingLocked: UInt64 {
        _activeGeneration
    }

    public var isRevoked: Bool {
        lock.lock()
        defer { lock.unlock() }
        return _isRevoked
    }

    internal var isRevokedAssumingLocked: Bool {
        _isRevoked
    }

    public func resetLanDwell() {
        lock.lock()
        defer { lock.unlock() }
        resetLanDwellLocked()
    }

    internal func resetLanDwellAssumingLocked() {
        resetLanDwellLocked()
    }

    public func revoke() {
        lock.lock()
        defer { lock.unlock() }
        _isRevoked = true
        resetLanDwellLocked()
    }

    public func evaluateLanCandidate(_ candidate: LanCandidateEvaluation) -> RoutePromotionDecision {
        lock.lock()
        defer { lock.unlock() }

        return evaluateLanCandidateAssumingLocked(candidate)
    }

    internal func evaluateLanCandidateAssumingLocked(_ candidate: LanCandidateEvaluation) -> RoutePromotionDecision {
        evaluateLanPromotionLocked(
            ssid: candidate.ssid,
            candidateAuthenticated: candidate.candidateAuthenticated,
            verifiedHostKeyMatchesPin: candidate.verifiedHostKeyMatchesPin,
            nowMs: candidate.observedAtMs
        )
    }

    @discardableResult
    public func cutover(
        to route: RemoteRouteKind,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        ssid: String? = nil,
        resetsRekeyWindow: Bool = false
    ) -> RoutePromotionDecision {
        lock.lock()
        defer { lock.unlock() }

        return cutoverAssumingLocked(
            to: route,
            candidateAuthenticated: candidateAuthenticated,
            verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
            nowMs: nowMs,
            ssid: ssid,
            resetsRekeyWindow: resetsRekeyWindow
        )
    }

    internal func cutoverAssumingLocked(
        to route: RemoteRouteKind,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        ssid: String? = nil,
        resetsRekeyWindow: Bool = false
    ) -> RoutePromotionDecision {
        guard !_isRevoked else {
            return .holdingCurrentRoute(reason: .deviceRevoked)
        }

        if route == .lanDirect {
            return evaluateLanPromotionLocked(
                ssid: ssid,
                candidateAuthenticated: candidateAuthenticated,
                verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
                nowMs: nowMs,
                resetsRekeyWindow: resetsRekeyWindow
            )
        }

        guard verifiedHostKeyMatchesPin else {
            resetLanDwellLocked()
            return .holdingCurrentRoute(reason: .hostKeyUnverified)
        }

        guard candidateAuthenticated else {
            resetLanDwellLocked()
            return .holdingCurrentRoute(reason: .candidateNotAuthenticated)
        }

        let rolledBack = updateClockLocked(nowMs: nowMs)

        let (nextGeneration, overflow) = _activeGeneration.addingReportingOverflow(1)
        guard !overflow else {
            return .holdingCurrentRoute(reason: .generationExhausted)
        }

        _activeGeneration = nextGeneration
        _activeRoute = route
        resetLanDwellLocked()

        if resetsRekeyWindow && !rolledBack {
            resetRekeyWindowLocked(nowMs: nowMs)
        }

        switch route {
        case .relay:
            return .cutoverToRelay(generation: _activeGeneration)
        case .cellular:
            return .cutoverToCellular(generation: _activeGeneration)
        case .lanDirect:
            return .holdingCurrentRoute(reason: .alreadyOnLanDirect)
        }
    }

    public func validateWrite(generation: UInt64) throws {
        lock.lock()
        let revoked = _isRevoked
        let active = _activeGeneration
        lock.unlock()

        guard !revoked else {
            throw RouteWriteError.deviceRevoked
        }
        if generation < active {
            throw RouteWriteError.staleConnectionGeneration(provided: generation, active: active)
        }
        if generation > active {
            throw RouteWriteError.futureConnectionGeneration(provided: generation, active: active)
        }
    }

    public func recordTraffic(inboundBytes: UInt64 = 0, outboundBytes: UInt64 = 0) {
        lock.lock()
        defer { lock.unlock() }
        let (nextInbound, inOverflow) = self.inboundBytes.addingReportingOverflow(inboundBytes)
        self.inboundBytes = inOverflow ? UInt64.max : nextInbound
        let (nextOutbound, outOverflow) = self.outboundBytes.addingReportingOverflow(outboundBytes)
        self.outboundBytes = outOverflow ? UInt64.max : nextOutbound
    }

    public func rekeyStatus(nowMs: Int64) -> RekeyStatus {
        lock.lock()
        defer { lock.unlock() }

        var reasons: Set<RekeyTriggerReason> = []
        let rolledBack = updateClockLocked(nowMs: nowMs)
        if rolledBack || clockRollbackDetected {
            reasons.insert(.clockRollbackDetected)
        } else {
            let (ageMs, overflow) = nowMs.subtractingReportingOverflow(sessionEstablishedAtMs)
            if overflow || ageMs >= Self.rekeyMaxSessionAgeMs {
                reasons.insert(.sessionAgeExceeded)
            }
        }
        if inboundBytes >= Self.rekeyMaxDirectionalBytes {
            reasons.insert(.inboundBytesExceeded)
        }
        if outboundBytes >= Self.rekeyMaxDirectionalBytes {
            reasons.insert(.outboundBytesExceeded)
        }
        return RekeyStatus(isRekeyRequired: !reasons.isEmpty, reasons: reasons)
    }

    public func resetRekeyWindow(nowMs: Int64) {
        lock.lock()
        defer { lock.unlock() }
        let rolledBack = updateClockLocked(nowMs: nowMs)
        guard !rolledBack else { return }
        resetRekeyWindowLocked(nowMs: nowMs)
    }

    public func validateLanResumeCandidate(
        ssid: String?,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        startDwellIfMissing: Bool = true
    ) -> RouteHoldReason? {
        lock.lock()
        defer { lock.unlock() }
        return validateLanResumeCandidateAssumingLocked(
            ssid: ssid,
            candidateAuthenticated: candidateAuthenticated,
            verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
            nowMs: nowMs,
            startDwellIfMissing: startDwellIfMissing
        )
    }

    internal func validateLanResumeCandidateAssumingLocked(
        ssid: String?,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        startDwellIfMissing: Bool = true
    ) -> RouteHoldReason? {
        switch validateLanDwellLocked(
            ssid: ssid,
            candidateAuthenticated: candidateAuthenticated,
            verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
            nowMs: nowMs,
            rejectAlreadyOnLan: false,
            startDwellIfMissing: startDwellIfMissing
        ) {
        case .eligible:
            return nil
        case .hold(let reason):
            return reason
        }
    }

    public func activateResumedRoute(
        route: RemoteRouteKind,
        connectionGeneration: UInt64,
        nowMs: Int64,
        ssid: String? = nil,
        candidateAuthenticated: Bool = false,
        verifiedHostKeyMatchesPin: Bool = false
    ) throws {
        lock.lock()
        defer { lock.unlock() }
        try activateResumedRouteLocked(
            route: route,
            connectionGeneration: connectionGeneration,
            nowMs: nowMs,
            ssid: ssid,
            candidateAuthenticated: candidateAuthenticated,
            verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin
        )
    }

    internal func activateResumedRouteLocked(
        route: RemoteRouteKind,
        connectionGeneration: UInt64,
        nowMs: Int64,
        ssid: String? = nil,
        candidateAuthenticated: Bool = false,
        verifiedHostKeyMatchesPin: Bool = false
    ) throws {
        guard !_isRevoked else {
            throw RouteWriteError.deviceRevoked
        }
        guard connectionGeneration > _activeGeneration else {
            throw RouteWriteError.staleConnectionGeneration(
                provided: connectionGeneration,
                active: _activeGeneration
            )
        }
        if route == .lanDirect {
            if case .hold(let reason) = validateLanDwellLocked(
                ssid: ssid,
                candidateAuthenticated: candidateAuthenticated,
                verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
                nowMs: nowMs,
                rejectAlreadyOnLan: false,
                startDwellIfMissing: true
            ) {
                throw RouteWriteError.lanRouteRejected(reason: reason)
            }
        } else {
            guard verifiedHostKeyMatchesPin else {
                resetLanDwellLocked()
                throw RouteWriteError.routeRejected(reason: .hostKeyUnverified)
            }
            guard candidateAuthenticated else {
                resetLanDwellLocked()
                throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
            }
        }
        guard !updateClockLocked(nowMs: nowMs) else {
            resetLanDwellLocked()
            throw ResumeTicketError.clockRollbackDetected
        }
        _activeRoute = route
        _activeGeneration = connectionGeneration
        resetLanDwellLocked()
        resetRekeyWindowLocked(nowMs: nowMs)
    }

    internal func rejectIfClockRollback(nowMs: Int64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return rejectIfClockRollbackAssumingLocked(nowMs: nowMs)
    }

    internal func rejectIfClockRollbackAssumingLocked(nowMs: Int64) -> Bool {
        let rolledBack = updateClockLocked(nowMs: nowMs)
        if rolledBack {
            resetLanDwellLocked()
        }
        return rolledBack
    }

    private enum LanDwellCheck {
        case eligible(elapsedMs: Int64)
        case hold(RouteHoldReason)
    }

    private func evaluateLanPromotionLocked(
        ssid: String?,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        resetsRekeyWindow: Bool = false
    ) -> RoutePromotionDecision {
        let elapsed: Int64
        switch validateLanDwellLocked(
            ssid: ssid,
            candidateAuthenticated: candidateAuthenticated,
            verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
            nowMs: nowMs,
            rejectAlreadyOnLan: true,
            startDwellIfMissing: true
        ) {
        case .eligible(let value):
            elapsed = value
        case .hold(let reason):
            return .holdingCurrentRoute(reason: reason)
        }

        let (nextGeneration, genOverflow) = _activeGeneration.addingReportingOverflow(1)
        guard !genOverflow else {
            return .holdingCurrentRoute(reason: .generationExhausted)
        }

        _activeGeneration = nextGeneration
        _activeRoute = .lanDirect
        resetLanDwellLocked()
        if resetsRekeyWindow {
            resetRekeyWindowLocked(nowMs: nowMs)
        }
        return .promotedToLan(generation: _activeGeneration, dwellMs: elapsed)
    }

    private func validateLanDwellLocked(
        ssid: String?,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        rejectAlreadyOnLan: Bool,
        startDwellIfMissing: Bool
    ) -> LanDwellCheck {
        guard !_isRevoked else {
            return .hold(.deviceRevoked)
        }

        guard verifiedHostKeyMatchesPin else {
            resetLanDwellLocked()
            return .hold(.hostKeyUnverified)
        }

        guard candidateAuthenticated else {
            resetLanDwellLocked()
            return .hold(.candidateNotAuthenticated)
        }

        if rejectAlreadyOnLan && _activeRoute == .lanDirect {
            return .hold(.alreadyOnLanDirect)
        }

        if updateClockLocked(nowMs: nowMs) {
            resetLanDwellLocked()
            return .hold(.insufficientLanDwell(elapsedMs: 0, requiredMs: Self.requiredLanDwellMs))
        }

        if lanStableSinceMs != nil, lanCandidateSsid != ssid {
            resetLanDwellLocked()
        }

        guard let startMs = lanStableSinceMs else {
            if startDwellIfMissing {
                lanStableSinceMs = nowMs
                lanCandidateSsid = ssid
            }
            return .hold(.insufficientLanDwell(elapsedMs: 0, requiredMs: Self.requiredLanDwellMs))
        }

        let (elapsed, elapsedOverflow) = nowMs.subtractingReportingOverflow(startMs)
        guard !elapsedOverflow, elapsed >= 0 else {
            if startDwellIfMissing {
                lanStableSinceMs = nowMs
                lanCandidateSsid = ssid
            } else {
                resetLanDwellLocked()
            }
            return .hold(.insufficientLanDwell(elapsedMs: 0, requiredMs: Self.requiredLanDwellMs))
        }

        guard elapsed >= Self.requiredLanDwellMs else {
            return .hold(.insufficientLanDwell(elapsedMs: elapsed, requiredMs: Self.requiredLanDwellMs))
        }

        return .eligible(elapsedMs: elapsed)
    }

    private func resetLanDwellLocked() {
        lanStableSinceMs = nil
        lanCandidateSsid = nil
    }

    private func updateClockLocked(nowMs: Int64) -> Bool {
        if nowMs < sessionEstablishedAtMs || highWaterClock.observe(nowMs) {
            clockRollbackDetected = true
            return true
        }
        return false
    }

    private func resetRekeyWindowLocked(nowMs: Int64) {
        sessionEstablishedAtMs = nowMs
        highWaterClock.advanceIfGreater(nowMs)
        clockRollbackDetected = false
        inboundBytes = 0
        outboundBytes = 0
    }
}

public struct ResumeTicket: Codable, Sendable, Equatable {
    public let ticketId: String
    public let hostId: String
    public let deviceId: String
    public let hostKeyEpoch: UInt64
    public let deviceEpoch: UInt64
    public let permissionEpoch: UInt64
    public let issuedAtMs: Int64
    public let expiresAtMs: Int64

    public init(
        ticketId: String,
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64,
        issuedAtMs: Int64,
        expiresAtMs: Int64
    ) {
        self.ticketId = ticketId
        self.hostId = hostId
        self.deviceId = deviceId
        self.hostKeyEpoch = hostKeyEpoch
        self.deviceEpoch = deviceEpoch
        self.permissionEpoch = permissionEpoch
        self.issuedAtMs = issuedAtMs
        self.expiresAtMs = expiresAtMs
    }
}

public enum ResumeTicketError: Error, Sendable, Equatable {
    case ttlExceedsLimit(ttlMs: Int64, maxTtlMs: Int64)
    case invalidExpiryWindow
    case invalidTicketId
    case duplicateActiveTicket
    case expired
    case alreadyConsumed
    case bindingMismatch
    case ticketRevoked
    case handshakeRequired
    case clockRollbackDetected
}

public final class ResumeTicketStore: @unchecked Sendable {
    public static let maxResumeTicketTtlMs: Int64 = 60_000
    public static let defaultMaxConsumedHistory = 256
    public static let isZeroRttBusinessWriteAllowed = false

    private struct ConsumedEntry {
        let ticketId: String
        let expiresAtMs: Int64
    }

    private let lock = NSLock()
    private let maxConsumedHistory: Int
    private let highWaterClock: MonotonicHighWaterClock
    private var activeTickets: [String: ResumeTicket] = [:]
    private var consumedTicketIds: Set<String> = []
    private var consumedOrder: [ConsumedEntry] = []

    public convenience init(maxConsumedHistory: Int = defaultMaxConsumedHistory) {
        self.init(
            maxConsumedHistory: maxConsumedHistory,
            highWaterClock: MonotonicHighWaterClock(initialMs: nil)
        )
    }

    internal init(
        maxConsumedHistory: Int,
        highWaterClock: MonotonicHighWaterClock
    ) {
        self.maxConsumedHistory = max(1, maxConsumedHistory)
        self.highWaterClock = highWaterClock
    }

    public var isZeroRttBusinessWriteAllowed: Bool {
        Self.isZeroRttBusinessWriteAllowed
    }

    public var consumedHistoryCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return consumedTicketIds.count
    }

    @discardableResult
    public func issue(
        ticketId: String,
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64 = 1,
        issuedAtMs: Int64,
        ttlMs: Int64 = maxResumeTicketTtlMs
    ) throws -> ResumeTicket {
        guard !ticketId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw ResumeTicketError.invalidTicketId
        }
        guard ttlMs > 0 else {
            throw ResumeTicketError.invalidExpiryWindow
        }
        guard ttlMs <= Self.maxResumeTicketTtlMs else {
            throw ResumeTicketError.ttlExceedsLimit(ttlMs: ttlMs, maxTtlMs: Self.maxResumeTicketTtlMs)
        }
        let (expiresAtMs, overflow) = issuedAtMs.addingReportingOverflow(ttlMs)
        guard !overflow else {
            throw ResumeTicketError.invalidExpiryWindow
        }

        lock.lock()
        defer { lock.unlock() }

        if highWaterClock.observe(issuedAtMs) {
            throw ResumeTicketError.clockRollbackDetected
        }

        pruneExpiredLocked(nowMs: issuedAtMs)

        guard !consumedTicketIds.contains(ticketId) else {
            throw ResumeTicketError.alreadyConsumed
        }
        guard activeTickets[ticketId] == nil else {
            throw ResumeTicketError.duplicateActiveTicket
        }

        let ticket = ResumeTicket(
            ticketId: ticketId,
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch,
            permissionEpoch: permissionEpoch,
            issuedAtMs: issuedAtMs,
            expiresAtMs: expiresAtMs
        )

        activeTickets.removeAll()
        activeTickets[ticketId] = ticket
        return ticket
    }

    @discardableResult
    public func consume(
        ticketId: String,
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64 = 1,
        newNoiseHandshakeCompleted: Bool,
        nowMs: Int64
    ) throws -> ResumeTicket {
        try consumeAtomically(
            ticketId: ticketId,
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch,
            permissionEpoch: permissionEpoch,
            newNoiseHandshakeCompleted: newNoiseHandshakeCompleted,
            nowMs: nowMs,
            beforeCommit: { _ in }
        )
    }

    @discardableResult
    internal func consumeAtomically(
        ticketId: String,
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64 = 1,
        newNoiseHandshakeCompleted: Bool,
        nowMs: Int64,
        beforeCommit: (Int64) throws -> Void
    ) throws -> ResumeTicket {
        guard !ticketId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            throw ResumeTicketError.invalidTicketId
        }

        lock.lock()
        defer { lock.unlock() }

        if let highWater = highWaterClock.observeAndReturnHighWater(nowMs) {
            pruneExpiredLocked(nowMs: highWater)
            throw ResumeTicketError.clockRollbackDetected
        }

        guard newNoiseHandshakeCompleted else {
            throw ResumeTicketError.handshakeRequired
        }

        if let candidate = activeTickets[ticketId], nowMs >= candidate.expiresAtMs {
            activeTickets.removeValue(forKey: ticketId)
            pruneExpiredLocked(nowMs: nowMs)
            throw ResumeTicketError.expired
        }

        pruneExpiredLocked(nowMs: nowMs)

        if consumedTicketIds.contains(ticketId) {
            throw ResumeTicketError.alreadyConsumed
        }

        guard let ticket = activeTickets[ticketId] else {
            throw ResumeTicketError.ticketRevoked
        }

        guard nowMs >= ticket.issuedAtMs && nowMs < ticket.expiresAtMs else {
            activeTickets.removeValue(forKey: ticketId)
            throw ResumeTicketError.expired
        }

        guard ticket.hostId == hostId,
              ticket.deviceId == deviceId,
              ticket.hostKeyEpoch == hostKeyEpoch,
              ticket.deviceEpoch == deviceEpoch,
              ticket.permissionEpoch == permissionEpoch else {
            throw ResumeTicketError.bindingMismatch
        }

        try beforeCommit(nowMs)

        activeTickets.removeValue(forKey: ticketId)
        recordConsumedLocked(ticketId: ticketId, expiresAtMs: ticket.expiresAtMs)
        return ticket
    }

    public func revokeAll() {
        lock.lock()
        defer { lock.unlock() }
        activeTickets.removeAll()
    }

    public var activeTicketCount: Int {
        lock.lock()
        defer { lock.unlock() }
        return activeTickets.count
    }

    private func pruneExpiredLocked(nowMs: Int64) {
        activeTickets = activeTickets.filter { _, ticket in
            nowMs < ticket.expiresAtMs
        }
        consumedOrder.removeAll { entry in
            if nowMs >= entry.expiresAtMs {
                consumedTicketIds.remove(entry.ticketId)
                return true
            }
            return false
        }
    }

    private func recordConsumedLocked(ticketId: String, expiresAtMs: Int64) {
        while consumedTicketIds.count >= maxConsumedHistory, !consumedOrder.isEmpty {
            let evicted = consumedOrder.removeFirst()
            consumedTicketIds.remove(evicted.ticketId)
        }
        consumedTicketIds.insert(ticketId)
        consumedOrder.append(ConsumedEntry(ticketId: ticketId, expiresAtMs: expiresAtMs))
    }
}

public struct RemoteEventCursors: Codable, Sendable, Equatable {
    public let wsFromSeq: UInt64?
    public let agUiLastEventId: String?
    public let computerLastEventId: String?
    public let requiresPermissionRecheck: Bool

    public init(
        wsFromSeq: UInt64? = nil,
        agUiLastEventId: String? = nil,
        computerLastEventId: String? = nil,
        requiresPermissionRecheck: Bool = false
    ) {
        self.wsFromSeq = wsFromSeq
        self.agUiLastEventId = agUiLastEventId
        self.computerLastEventId = computerLastEventId
        self.requiresPermissionRecheck = requiresPermissionRecheck
    }
}

public final class RemoteCursorStore: @unchecked Sendable {
    private let lock = NSLock()
    private var wsFromSeq: UInt64?
    private var agUiLastEventId: String?
    private var agUiLastRunSeq: Int64?
    private var agUiLastGlobalSeq: Int64?
    private var computerLastEventId: String?
    private var computerLastGlobalSeq: Int64?
    private var requiresPermissionRecheck = false
    private var currentScope: MobileScope
    private var currentPermissionEpoch: UInt64
    private var currentAllowedProjectIds: Set<String>

    public init(
        initialScope: MobileScope = .readonly,
        initialPermissionEpoch: UInt64 = 1,
        initialAllowedProjectIds: Set<String> = []
    ) {
        self.currentScope = initialScope
        self.currentPermissionEpoch = initialPermissionEpoch
        self.currentAllowedProjectIds = initialAllowedProjectIds
    }

    public var snapshot: RemoteEventCursors {
        lock.lock()
        defer { lock.unlock() }
        return RemoteEventCursors(
            wsFromSeq: wsFromSeq,
            agUiLastEventId: agUiLastEventId,
            computerLastEventId: computerLastEventId,
            requiresPermissionRecheck: requiresPermissionRecheck
        )
    }

    public var permissionEpoch: UInt64 {
        lock.lock()
        defer { lock.unlock() }
        return currentPermissionEpoch
    }

    public var scope: MobileScope {
        lock.lock()
        defer { lock.unlock() }
        return currentScope
    }

    public var allowedProjectIds: Set<String> {
        lock.lock()
        defer { lock.unlock() }
        return currentAllowedProjectIds
    }

    @discardableResult
    public func commitCursorAfterViewApply(
        wsFromSeq: UInt64? = nil,
        agUiLastEventId: String? = nil,
        computerLastEventId: String? = nil,
        eventPermissionEpoch: UInt64,
        viewApplied: Bool
    ) -> Bool {
        guard viewApplied else { return false }

        let parsedAgUi: (runSeq: Int64, globalSeq: Int64)?
        if let agUiLastEventId {
            guard let parsed = Self.parseAgUiEventId(agUiLastEventId) else {
                return false
            }
            parsedAgUi = parsed
        } else {
            parsedAgUi = nil
        }

        let parsedComputer: Int64?
        if let computerLastEventId {
            guard let parsed = Self.parseComputerEventId(computerLastEventId) else {
                return false
            }
            parsedComputer = parsed
        } else {
            parsedComputer = nil
        }

        lock.lock()
        defer { lock.unlock() }

        guard !requiresPermissionRecheck, eventPermissionEpoch == currentPermissionEpoch else {
            return false
        }

        if let wsFromSeq {
            if let existing = self.wsFromSeq {
                if wsFromSeq >= existing {
                    self.wsFromSeq = wsFromSeq
                }
            } else {
                self.wsFromSeq = wsFromSeq
            }
        }

        if let agUiLastEventId, let parsedAgUi {
            let globalOk = agUiLastGlobalSeq.map { parsedAgUi.globalSeq >= $0 } ?? true
            let runOk = agUiLastRunSeq.map { parsedAgUi.runSeq >= $0 } ?? true
            if globalOk && runOk {
                self.agUiLastRunSeq = parsedAgUi.runSeq
                self.agUiLastGlobalSeq = parsedAgUi.globalSeq
                self.agUiLastEventId = agUiLastEventId
            }
        }

        if let computerLastEventId, let parsedComputer {
            let globalOk = computerLastGlobalSeq.map { parsedComputer >= $0 } ?? true
            if globalOk {
                self.computerLastGlobalSeq = parsedComputer
                self.computerLastEventId = computerLastEventId
            }
        }

        return true
    }

    public func handlePermissionChanged(
        scope: MobileScope,
        permissionEpoch: UInt64,
        allowedProjectIds: Set<String>
    ) {
        lock.lock()
        defer { lock.unlock() }

        guard scope != currentScope
            || permissionEpoch != currentPermissionEpoch
            || allowedProjectIds != currentAllowedProjectIds else {
            return
        }

        if permissionEpoch >= currentPermissionEpoch {
            currentScope = scope
            currentPermissionEpoch = permissionEpoch
            currentAllowedProjectIds = allowedProjectIds
        }
        clearCursorsLocked()
    }

    @discardableResult
    public func confirmPermissionRecheck(forEpoch epoch: UInt64) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard epoch == currentPermissionEpoch else {
            return false
        }
        requiresPermissionRecheck = false
        return true
    }

    public func clearAll() {
        lock.lock()
        defer { lock.unlock() }
        clearCursorsLocked()
    }

    private func clearCursorsLocked() {
        wsFromSeq = nil
        agUiLastEventId = nil
        agUiLastRunSeq = nil
        agUiLastGlobalSeq = nil
        computerLastEventId = nil
        computerLastGlobalSeq = nil
        requiresPermissionRecheck = true
    }

    private static func parseAgUiEventId(_ raw: String) -> (runSeq: Int64, globalSeq: Int64)? {
        guard raw.hasPrefix("r:") else { return nil }
        let remainder = raw.dropFirst(2)
        guard let separatorRange = remainder.range(of: ",g:") else { return nil }
        let runPart = remainder[..<separatorRange.lowerBound]
        let globalPart = remainder[separatorRange.upperBound...]
        guard let runSeq = parseStrictAsciiInt64(runPart),
              let globalSeq = parseStrictAsciiInt64(globalPart) else {
            return nil
        }
        return (runSeq: runSeq, globalSeq: globalSeq)
    }

    private static func parseComputerEventId(_ raw: String) -> Int64? {
        guard raw.hasPrefix("g:") else { return nil }
        return parseStrictAsciiInt64(raw.dropFirst(2))
    }

    private static func parseStrictAsciiInt64(_ slice: Substring) -> Int64? {
        let utf8 = slice.utf8
        guard !utf8.isEmpty else { return nil }
        var value: Int64 = 0
        for byte in utf8 {
            guard byte >= 48 && byte <= 57 else { return nil }
            let digit = Int64(byte - 48)
            let (multiplied, mulOverflow) = value.multipliedReportingOverflow(by: 10)
            if mulOverflow { return nil }
            let (added, addOverflow) = multiplied.addingReportingOverflow(digit)
            if addOverflow { return nil }
            value = added
        }
        return value
    }
}

public enum RemoteRequestKind: String, Codable, Sendable, Equatable {
    case idempotentRead
    case messageSend
    case abort
    case approve
    case gitCommit
    case gitPush
    case agentRun
    case deviceEnroll
    case deviceRevoke
    case settingsWrite
}

public struct RemoteRequestDescriptor: Sendable, Equatable {
    public let kind: RemoteRequestKind
    public let clientMessageId: String?

    public init(kind: RemoteRequestKind, clientMessageId: String? = nil) {
        self.kind = kind
        self.clientMessageId = clientMessageId
    }
}

public enum RemoteRetryPolicy {
    public static func canAutoRetry(request: RemoteRequestDescriptor) -> Bool {
        switch request.kind {
        case .idempotentRead:
            return true
        case .abort, .approve, .gitCommit, .gitPush, .agentRun, .deviceEnroll, .deviceRevoke, .settingsWrite:
            return false
        case .messageSend:
            guard let id = request.clientMessageId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !id.isEmpty else {
                return false
            }
            return true
        }
    }
}

public final class RemoteContinuityAdapter: Sendable {
    private final class PathObserverStartState: @unchecked Sendable {
        var currentToken: UInt64 = 0
    }

    private struct AuthenticatedGenerationBinding: Equatable {
        let generation: UInt64
        let hostKeyEpoch: UInt64
        let deviceEpoch: UInt64
        let permissionEpoch: UInt64
        let transportEpoch: UInt64
        let pinnedHostKey: PinnedHostKey?
    }

    private final class AuthenticatedGenerationState: @unchecked Sendable {
        var binding: AuthenticatedGenerationBinding?
        var driftHoldReason: RouteHoldReason?
    }

    private let lifecycleLock = NSRecursiveLock()
    private let pathObserverStartState = PathObserverStartState()
    private let authenticatedGenerationState = AuthenticatedGenerationState()
    public let isEncryptedRemoteEnabled: Bool
    public let isZeroRttBusinessWriteAllowed = false
    public let pathObserver: EncryptedRemotePathObserver
    public let stateMachine: RemoteContinuityStateMachine
    public let pinStore: HostKeyPinStore
    public let routeController: RemoteRouteController
    public let resumeTicketStore: ResumeTicketStore
    public let cursorStore: RemoteCursorStore

    public init(
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64 = 1,
        deviceEpoch: UInt64 = 1,
        permissionEpoch: UInt64 = 1,
        initialScope: MobileScope = .readonly,
        initialAllowedProjectIds: Set<String> = [],
        isEncryptedRemoteEnabled: Bool = false,
        pathProvider: any RemoteNetworkPathProviding = NWPathMonitorProvider(),
        dualSignatureVerifier: any DualSignatureVerifier = CryptoKitP256DualSignatureVerifier(),
        initialRoute: RemoteRouteKind = .relay,
        initialGeneration: UInt64 = 1,
        sessionEstablishedAtMs: Int64 = 0,
        maxConsumedTicketHistory: Int = ResumeTicketStore.defaultMaxConsumedHistory,
        ticketIdGenerator: @escaping @Sendable () -> String = { UUID().uuidString }
    ) {
        let sharedClock = MonotonicHighWaterClock(initialMs: sessionEstablishedAtMs)
        let ticketStore = ResumeTicketStore(
            maxConsumedHistory: maxConsumedTicketHistory,
            highWaterClock: sharedClock
        )
        self.isEncryptedRemoteEnabled = isEncryptedRemoteEnabled
        self.resumeTicketStore = ticketStore
        self.pathObserver = EncryptedRemotePathObserver(
            provider: pathProvider,
            isEncryptedRemoteEnabled: isEncryptedRemoteEnabled
        )
        self.stateMachine = RemoteContinuityStateMachine(
            hostId: hostId,
            deviceId: deviceId,
            hostKeyEpoch: hostKeyEpoch,
            deviceEpoch: deviceEpoch,
            permissionEpoch: permissionEpoch,
            resumeTicketStore: ticketStore,
            ticketIdGenerator: ticketIdGenerator
        )
        self.pinStore = HostKeyPinStore(verifier: dualSignatureVerifier)
        self.routeController = RemoteRouteController(
            initialRoute: initialRoute,
            initialGeneration: initialGeneration,
            sessionEstablishedAtMs: sessionEstablishedAtMs,
            lock: self.lifecycleLock,
            highWaterClock: sharedClock
        )
        self.cursorStore = RemoteCursorStore(
            initialScope: initialScope,
            initialPermissionEpoch: permissionEpoch,
            initialAllowedProjectIds: initialAllowedProjectIds
        )
    }

    public func startPathObserver(onChange: @escaping @Sendable (RemoteNetworkPathSnapshot) -> Void) {
        lifecycleLock.lock()
        guard isEncryptedRemoteEnabled && stateMachine.isTrusted else {
            lifecycleLock.unlock()
            return
        }
        let (nextToken, overflow) = pathObserverStartState.currentToken.addingReportingOverflow(1)
        guard !overflow else {
            lifecycleLock.unlock()
            return
        }
        pathObserverStartState.currentToken = nextToken
        let startToken = nextToken
        lifecycleLock.unlock()

        let guardedOnChange: @Sendable (RemoteNetworkPathSnapshot) -> Void = { [weak self] snapshot in
            guard let self else { return }
            self.lifecycleLock.lock()
            let trusted = self.stateMachine.isTrusted
            if trusted && (snapshot.status != .satisfied || snapshot.transportKind != .wifi) {
                self.routeController.resetLanDwell()
            }
            self.lifecycleLock.unlock()
            guard trusted else { return }
            onChange(snapshot)
        }

        pathObserver.start(token: startToken, onChange: guardedOnChange)

        lifecycleLock.lock()
        let revoked = !stateMachine.isTrusted
        let isStale = startToken != pathObserverStartState.currentToken
        lifecycleLock.unlock()

        if revoked {
            pathObserver.stopAll()
        } else if isStale {
            pathObserver.stop(ifToken: startToken)
        }
    }

    @discardableResult
    public func handleDisconnect(
        _ reason: RemoteDisconnectReason,
        nowMs: Int64
    ) -> RemoteDisconnectOutcome {
        switch reason {
        case .transportLost:
            guard isEncryptedRemoteEnabled else {
                lifecycleLock.lock()
                routeController.resetLanDwellAssumingLocked()
                let disabledOutcome = RemoteDisconnectOutcome(
                    reason: .transportLost,
                    preservesDeviceTrust: stateMachine.isTrusted,
                    preservesBookmarksAndTrust: stateMachine.bookmarksPreserved,
                    shouldInvokeAfAbort: false,
                    shouldDisconnectMobileDevicesAndHold: false,
                    shouldInvalidateResumeTicket: false,
                    shouldCloseActiveChannels: false,
                    shouldRequestBookmarkAndSessionWipe: false,
                    shouldScheduleBoundedResume: false,
                    resumeTicket: nil,
                    deviceEpoch: stateMachine.deviceEpoch,
                    userAbortRequested: stateMachine.userAbortRequested
                )
                lifecycleLock.unlock()
                return disabledOutcome
            }
            lifecycleLock.lock()
            let preState: (
                snapshot: RemoteContinuityStateMachine.TransportLostPreSnapshot,
                pin: PinnedHostKey?
            )? = stateMachine.withTrustLock {
                guard let snapshot = stateMachine.transportLostPreSnapshotLocked() else {
                    return nil
                }
                let pin = pinStore.withPinLock {
                    pinStore.pinnedKeyLocked(for: snapshot.hostId)
                }
                return (snapshot: snapshot, pin: pin)
            }
            guard let preState else {
                let revokedOutcome = stateMachine.withTrustLock {
                    stateMachine.revokedTransportLostOutcomeLocked()
                }
                lifecycleLock.unlock()
                return revokedOutcome
            }
            lifecycleLock.unlock()

            let preGeneratedTicketId = stateMachine.nextTicketId()

            lifecycleLock.lock()
            let transportOutcome: RemoteDisconnectOutcome = stateMachine.withTrustLock {
                pinStore.withPinLock {
                    let livePin = pinStore.pinnedKeyLocked(for: preState.snapshot.hostId)
                    guard livePin == preState.pin else {
                        guard stateMachine.transportLostPreSnapshotLocked() != nil else {
                            return stateMachine.revokedTransportLostOutcomeLocked()
                        }
                        authenticatedGenerationState.binding = nil
                        authenticatedGenerationState.driftHoldReason = .hostKeyUnverified
                        routeController.resetLanDwellAssumingLocked()
                        return stateMachine.driftedTransportLostOutcomeLocked()
                    }
                    let result = stateMachine.commitTransportLostLocked(
                        nowMs: nowMs,
                        preSnapshot: preState.snapshot,
                        preGeneratedTicketId: preGeneratedTicketId
                    )
                    if result.committed {
                        authenticatedGenerationState.binding = nil
                        routeController.resetLanDwellAssumingLocked()
                    }
                    return result.outcome
                }
            }
            lifecycleLock.unlock()
            return transportOutcome
        case .deviceRevoked:
            lifecycleLock.lock()
            authenticatedGenerationState.binding = nil
            authenticatedGenerationState.driftHoldReason = nil
            let outcome = stateMachine.handleDisconnect(reason, nowMs: nowMs)
            cursorStore.clearAll()
            resumeTicketStore.revokeAll()
            routeController.revoke()
            let (nextToken, overflow) = pathObserverStartState.currentToken.addingReportingOverflow(1)
            let invalidated = overflow ? UInt64.max : nextToken
            pathObserverStartState.currentToken = invalidated
            lifecycleLock.unlock()
            pathObserver.stopAll(invalidatingThrough: invalidated)
            return outcome
        case .userAbort:
            lifecycleLock.lock()
            defer { lifecycleLock.unlock() }
            guard isEncryptedRemoteEnabled else {
                return RemoteDisconnectOutcome(
                    reason: .userAbort,
                    preservesDeviceTrust: stateMachine.isTrusted,
                    preservesBookmarksAndTrust: stateMachine.bookmarksPreserved,
                    shouldInvokeAfAbort: false,
                    shouldDisconnectMobileDevicesAndHold: false,
                    shouldInvalidateResumeTicket: false,
                    shouldCloseActiveChannels: false,
                    shouldRequestBookmarkAndSessionWipe: false,
                    shouldScheduleBoundedResume: false,
                    resumeTicket: nil,
                    deviceEpoch: stateMachine.deviceEpoch,
                    userAbortRequested: false
                )
            }
            return stateMachine.handleDisconnect(reason, nowMs: nowMs)
        }
    }

    @discardableResult
    public func rotateHostKey(_ proof: HostKeyRotationProof) throws -> PinnedHostKey {
        lifecycleLock.lock()
        guard isEncryptedRemoteEnabled else {
            lifecycleLock.unlock()
            throw RemoteContinuityError.encryptedRemoteDisabled
        }
        let snapshot: (
            binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
            pin: PinnedHostKey,
            prepared: HostKeyPinStore.PreparedRotation
        )
        do {
            snapshot = try stateMachine.withTrustLock {
                guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                    throw RouteWriteError.deviceRevoked
                }
                guard proof.hostId == binding.hostId else {
                    throw HostKeyPinError.hostIdMismatch(expected: binding.hostId, provided: proof.hostId)
                }
                guard proof.prevEpoch == binding.hostKeyEpoch else {
                    throw HostKeyPinError.previousEpochMismatch(
                        current: binding.hostKeyEpoch,
                        provided: proof.prevEpoch
                    )
                }
                return try pinStore.withPinLock {
                    guard let currentPin = pinStore.pinnedKeyLocked(for: binding.hostId) else {
                        throw HostKeyPinError.hostNotPinned(hostId: binding.hostId)
                    }
                    let prepared = try pinStore.prepareRotation(proof, against: currentPin)
                    return (binding: binding, pin: currentPin, prepared: prepared)
                }
            }
        } catch {
            lifecycleLock.unlock()
            throw error
        }
        lifecycleLock.unlock()

        guard pinStore.verifyRotationSignature(proof: proof, currentEpoch: snapshot.pin.hostKeyEpoch) else {
            throw HostKeyPinError.invalidDualSignature(hostId: proof.hostId)
        }

        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            throw RemoteContinuityError.encryptedRemoteDisabled
        }
        let rotated = try stateMachine.withTrustLock { () -> PinnedHostKey in
            guard let liveBinding = stateMachine.trustBindingSnapshotLocked() else {
                throw RouteWriteError.deviceRevoked
            }
            guard liveBinding.hostId == snapshot.binding.hostId else {
                throw HostKeyPinError.hostIdMismatch(expected: liveBinding.hostId, provided: proof.hostId)
            }
            guard liveBinding.deviceId == snapshot.binding.deviceId,
                  liveBinding.deviceEpoch == snapshot.binding.deviceEpoch else {
                throw RouteWriteError.deviceRevoked
            }
            guard liveBinding.hostKeyEpoch == snapshot.binding.hostKeyEpoch else {
                throw HostKeyPinError.previousEpochMismatch(
                    current: liveBinding.hostKeyEpoch,
                    provided: proof.prevEpoch
                )
            }
            return try pinStore.withPinLock {
                guard let livePin = pinStore.pinnedKeyLocked(for: liveBinding.hostId) else {
                    throw HostKeyPinError.hostNotPinned(hostId: liveBinding.hostId)
                }
                guard livePin == snapshot.pin else {
                    if proof.prevEpoch != livePin.hostKeyEpoch {
                        throw HostKeyPinError.previousEpochMismatch(
                            current: livePin.hostKeyEpoch,
                            provided: proof.prevEpoch
                        )
                    }
                    throw HostKeyPinError.previousKeyMismatch(hostId: proof.hostId)
                }
                let updated = pinStore.commitPreparedRotationLocked(
                    hostId: proof.hostId,
                    prepared: snapshot.prepared,
                    newEpoch: proof.newEpoch
                )
                authenticatedGenerationState.binding = nil
                stateMachine.updateHostKeyEpochLocked(updated.hostKeyEpoch)
                return updated
            }
        }
        routeController.resetLanDwell()
        resumeTicketStore.revokeAll()
        return rotated
    }

    @discardableResult
    public func issueResumeTicket(
        ticketId: String? = nil,
        issuedAtMs: Int64,
        ttlMs: Int64 = ResumeTicketStore.maxResumeTicketTtlMs
    ) throws -> ResumeTicket {
        guard isEncryptedRemoteEnabled else {
            throw RemoteContinuityError.encryptedRemoteDisabled
        }
        let preState: (
            binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
            pin: PinnedHostKey?
        )
        let resolvedTicketId: String
        if let ticketId {
            lifecycleLock.lock()
            defer { lifecycleLock.unlock() }
            return try stateMachine.withTrustLock {
                guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                    throw ResumeTicketError.ticketRevoked
                }
                return try resumeTicketStore.issue(
                    ticketId: ticketId,
                    hostId: binding.hostId,
                    deviceId: binding.deviceId,
                    hostKeyEpoch: binding.hostKeyEpoch,
                    deviceEpoch: binding.deviceEpoch,
                    permissionEpoch: binding.permissionEpoch,
                    issuedAtMs: issuedAtMs,
                    ttlMs: ttlMs
                )
            }
        } else {
            lifecycleLock.lock()
            let captured: (
                binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
                pin: PinnedHostKey?
            )? = stateMachine.withTrustLock {
                guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                    return nil
                }
                let pin = pinStore.withPinLock {
                    pinStore.pinnedKeyLocked(for: binding.hostId)
                }
                return (binding: binding, pin: pin)
            }
            lifecycleLock.unlock()
            guard let captured else {
                throw ResumeTicketError.ticketRevoked
            }
            preState = captured
            resolvedTicketId = stateMachine.nextTicketId()
        }
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        return try stateMachine.withTrustLock {
            guard let liveBinding = stateMachine.trustBindingSnapshotLocked() else {
                throw ResumeTicketError.ticketRevoked
            }
            guard liveBinding.hostId == preState.binding.hostId,
                  liveBinding.deviceId == preState.binding.deviceId,
                  liveBinding.hostKeyEpoch == preState.binding.hostKeyEpoch,
                  liveBinding.deviceEpoch == preState.binding.deviceEpoch,
                  liveBinding.permissionEpoch == preState.binding.permissionEpoch,
                  liveBinding.transportEpoch == preState.binding.transportEpoch else {
                throw ResumeTicketError.bindingMismatch
            }
            return try pinStore.withPinLock {
                let livePin = pinStore.pinnedKeyLocked(for: liveBinding.hostId)
                guard livePin == preState.pin else {
                    throw ResumeTicketError.bindingMismatch
                }
                return try resumeTicketStore.issue(
                    ticketId: resolvedTicketId,
                    hostId: liveBinding.hostId,
                    deviceId: liveBinding.deviceId,
                    hostKeyEpoch: liveBinding.hostKeyEpoch,
                    deviceEpoch: liveBinding.deviceEpoch,
                    permissionEpoch: liveBinding.permissionEpoch,
                    issuedAtMs: issuedAtMs,
                    ttlMs: ttlMs
                )
            }
        }
    }

    public func handlePermissionChanged(
        scope: MobileScope,
        permissionEpoch: UInt64,
        allowedProjectIds: Set<String>
    ) {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        let trusted = stateMachine.withTrustLock { () -> Bool in
            guard let binding = stateMachine.trustBindingSnapshotLocked() else { return false }
            let previousEpoch = binding.permissionEpoch
            stateMachine.updatePermissionEpochLocked(permissionEpoch)
            let updatedEpoch = stateMachine.permissionEpochLocked()
            if permissionEpoch != previousEpoch
                || authenticatedGenerationState.binding?.permissionEpoch != updatedEpoch {
                authenticatedGenerationState.binding = nil
                if authenticatedGenerationState.driftHoldReason == nil {
                    authenticatedGenerationState.driftHoldReason = .candidateNotAuthenticated
                }
                routeController.resetLanDwellAssumingLocked()
            }
            return true
        }
        guard trusted else { return }
        cursorStore.handlePermissionChanged(
            scope: scope,
            permissionEpoch: permissionEpoch,
            allowedProjectIds: allowedProjectIds
        )
        resumeTicketStore.revokeAll()
    }

    @discardableResult
    public func activateInitialSession(
        sessionId: String,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool
    ) throws -> UInt64 {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            throw RouteWriteError.encryptedRemoteDisabled
        }
        guard !routeController.isRevoked else {
            throw RouteWriteError.deviceRevoked
        }
        let activeGeneration = routeController.activeGeneration
        let activeRoute = routeController.activeRoute
        let activationError: RouteWriteError? = stateMachine.withTrustLock {
            guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                return .deviceRevoked
            }
            guard case .closed = binding.physicalSocket else {
                return .zeroRttNotAllowed
            }
            guard verifiedHostKeyMatchesPin else {
                return .routeRejected(reason: .hostKeyUnverified)
            }
            guard candidateAuthenticated else {
                return .routeRejected(reason: .candidateNotAuthenticated)
            }
            pinStore.withPinLock {
                let pinnedHostKey = pinStore.pinnedKeyLocked(for: binding.hostId)
                recordAuthenticatedGenerationLocked(
                    generation: activeGeneration,
                    binding: binding,
                    pinnedHostKey: pinnedHostKey
                )
            }
            stateMachine.markLogicalSessionActiveLocked(sessionId: sessionId)
            stateMachine.markSocketConnectedLocked(generation: activeGeneration, route: activeRoute)
            return nil
        }
        if let activationError {
            if case .routeRejected = activationError {
                routeController.resetLanDwell()
            }
            throw activationError
        }
        return activeGeneration
    }

    public func evaluateLanCandidate(_ candidate: LanCandidateEvaluation) -> RoutePromotionDecision {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            return .holdingCurrentRoute(reason: .encryptedRemoteDisabled)
        }
        return stateMachine.withTrustLock {
            guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                authenticatedGenerationState.binding = nil
                return .holdingCurrentRoute(reason: .deviceRevoked)
            }
            return pinStore.withPinLock {
                let livePin = pinStore.pinnedKeyLocked(for: binding.hostId)
                if let driftReason = promotionDriftReasonLocked(
                    binding: binding,
                    livePin: livePin,
                    expectedHostKeyEpoch: candidate.expectedHostKeyEpoch,
                    expectedDeviceEpoch: candidate.expectedDeviceEpoch,
                    expectedPermissionEpoch: candidate.expectedPermissionEpoch,
                    expectedPinnedHostKey: candidate.expectedPinnedHostKey
                ) {
                    authenticatedGenerationState.binding = nil
                    authenticatedGenerationState.driftHoldReason = driftReason
                    routeController.resetLanDwellAssumingLocked()
                    return .holdingCurrentRoute(reason: driftReason)
                }
                let decision = routeController.evaluateLanCandidateAssumingLocked(candidate)
                recordPromotedDecisionLocked(decision, binding: binding, pinnedHostKey: livePin)
                return decision
            }
        }
    }

    @discardableResult
    public func cutover(
        to route: RemoteRouteKind,
        candidateAuthenticated: Bool,
        verifiedHostKeyMatchesPin: Bool,
        nowMs: Int64,
        ssid: String? = nil,
        resetsRekeyWindow: Bool = false,
        expectedHostKeyEpoch: UInt64? = nil,
        expectedDeviceEpoch: UInt64? = nil,
        expectedPermissionEpoch: UInt64? = nil,
        expectedPinnedHostKey: PinnedHostKey? = nil
    ) -> RoutePromotionDecision {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            return .holdingCurrentRoute(reason: .encryptedRemoteDisabled)
        }
        return stateMachine.withTrustLock {
            guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                authenticatedGenerationState.binding = nil
                return .holdingCurrentRoute(reason: .deviceRevoked)
            }
            return pinStore.withPinLock {
                let livePin = pinStore.pinnedKeyLocked(for: binding.hostId)
                if let driftReason = promotionDriftReasonLocked(
                    binding: binding,
                    livePin: livePin,
                    expectedHostKeyEpoch: expectedHostKeyEpoch,
                    expectedDeviceEpoch: expectedDeviceEpoch,
                    expectedPermissionEpoch: expectedPermissionEpoch,
                    expectedPinnedHostKey: expectedPinnedHostKey
                ) {
                    authenticatedGenerationState.binding = nil
                    authenticatedGenerationState.driftHoldReason = driftReason
                    routeController.resetLanDwellAssumingLocked()
                    return .holdingCurrentRoute(reason: driftReason)
                }
                let decision = routeController.cutoverAssumingLocked(
                    to: route,
                    candidateAuthenticated: candidateAuthenticated,
                    verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
                    nowMs: nowMs,
                    ssid: ssid,
                    resetsRekeyWindow: resetsRekeyWindow
                )
                recordPromotedDecisionLocked(decision, binding: binding, pinnedHostKey: livePin)
                return decision
            }
        }
    }

    private func promotionDriftReasonLocked(
        binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
        livePin: PinnedHostKey?,
        expectedHostKeyEpoch: UInt64?,
        expectedDeviceEpoch: UInt64?,
        expectedPermissionEpoch: UInt64?,
        expectedPinnedHostKey: PinnedHostKey?
    ) -> RouteHoldReason? {
        if let expectedPinnedHostKey, expectedPinnedHostKey != livePin {
            return .hostKeyUnverified
        }
        if let expectedHostKeyEpoch, expectedHostKeyEpoch != binding.hostKeyEpoch {
            return .hostKeyUnverified
        }
        if let expectedDeviceEpoch, expectedDeviceEpoch != binding.deviceEpoch {
            return .candidateNotAuthenticated
        }
        if let expectedPermissionEpoch, expectedPermissionEpoch != binding.permissionEpoch {
            return .candidateNotAuthenticated
        }
        if let livePin, livePin.hostKeyEpoch != binding.hostKeyEpoch {
            return .hostKeyUnverified
        }
        if let existing = authenticatedGenerationState.binding {
            if existing.pinnedHostKey != livePin || existing.hostKeyEpoch != binding.hostKeyEpoch {
                return .hostKeyUnverified
            }
            if existing.deviceEpoch != binding.deviceEpoch
                || existing.permissionEpoch != binding.permissionEpoch
                || existing.transportEpoch != binding.transportEpoch {
                return .candidateNotAuthenticated
            }
        }
        if let driftHoldReason = authenticatedGenerationState.driftHoldReason {
            let hasFullExpectedBinding = expectedHostKeyEpoch != nil
                && expectedDeviceEpoch != nil
                && expectedPermissionEpoch != nil
                && (livePin == nil || expectedPinnedHostKey != nil)
            if !hasFullExpectedBinding {
                return driftHoldReason
            }
        }
        return nil
    }

    private func recordAuthenticatedGenerationLocked(
        generation: UInt64,
        binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
        pinnedHostKey: PinnedHostKey?
    ) {
        authenticatedGenerationState.driftHoldReason = nil
        authenticatedGenerationState.binding = AuthenticatedGenerationBinding(
            generation: generation,
            hostKeyEpoch: binding.hostKeyEpoch,
            deviceEpoch: binding.deviceEpoch,
            permissionEpoch: binding.permissionEpoch,
            transportEpoch: binding.transportEpoch,
            pinnedHostKey: pinnedHostKey
        )
    }

    private func recordPromotedDecisionLocked(
        _ decision: RoutePromotionDecision,
        binding: RemoteContinuityStateMachine.TrustBindingSnapshot,
        pinnedHostKey: PinnedHostKey?
    ) {
        let generation: UInt64
        let route: RemoteRouteKind
        switch decision {
        case .promotedToLan(let promotedGeneration, _):
            generation = promotedGeneration
            route = .lanDirect
        case .cutoverToRelay(let promotedGeneration):
            generation = promotedGeneration
            route = .relay
        case .cutoverToCellular(let promotedGeneration):
            generation = promotedGeneration
            route = .cellular
        case .holdingCurrentRoute:
            return
        }
        recordAuthenticatedGenerationLocked(
            generation: generation,
            binding: binding,
            pinnedHostKey: pinnedHostKey
        )
        stateMachine.markSocketConnectedLocked(generation: generation, route: route)
    }

    public func validateWrite(generation: UInt64) throws {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            throw RouteWriteError.encryptedRemoteDisabled
        }
        let routeResult = Result { try routeController.validateWrite(generation: generation) }
        try stateMachine.withTrustLock {
            guard let currentBinding = stateMachine.trustBindingSnapshotLocked() else {
                throw RouteWriteError.deviceRevoked
            }
            guard case .active = currentBinding.logicalSession else {
                throw RouteWriteError.zeroRttNotAllowed
            }
            try routeResult.get()
            try pinStore.withPinLock {
                guard let authenticated = authenticatedGenerationState.binding,
                      authenticated.generation == generation else {
                    throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
                }
                guard case let .connected(connectedGeneration, _) = currentBinding.physicalSocket,
                      connectedGeneration == generation else {
                    authenticatedGenerationState.binding = nil
                    if authenticatedGenerationState.driftHoldReason == nil {
                        authenticatedGenerationState.driftHoldReason = .candidateNotAuthenticated
                    }
                    routeController.resetLanDwellAssumingLocked()
                    throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
                }
                let livePin = pinStore.pinnedKeyLocked(for: currentBinding.hostId)
                let hostKeyDrifted = authenticated.hostKeyEpoch != currentBinding.hostKeyEpoch
                    || authenticated.pinnedHostKey != livePin
                    || (livePin != nil && livePin?.hostKeyEpoch != currentBinding.hostKeyEpoch)
                if hostKeyDrifted {
                    authenticatedGenerationState.binding = nil
                    authenticatedGenerationState.driftHoldReason = .hostKeyUnverified
                    routeController.resetLanDwellAssumingLocked()
                    throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
                }
                guard authenticated.deviceEpoch == currentBinding.deviceEpoch,
                      authenticated.permissionEpoch == currentBinding.permissionEpoch,
                      authenticated.transportEpoch == currentBinding.transportEpoch else {
                    authenticatedGenerationState.binding = nil
                    if authenticatedGenerationState.driftHoldReason == nil {
                        authenticatedGenerationState.driftHoldReason = .candidateNotAuthenticated
                    }
                    routeController.resetLanDwellAssumingLocked()
                    throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
                }
            }
        }
    }

    public func recordTraffic(inboundBytes: UInt64 = 0, outboundBytes: UInt64 = 0) throws {
        guard isEncryptedRemoteEnabled else {
            throw RemoteContinuityError.encryptedRemoteDisabled
        }
        guard stateMachine.isTrusted else {
            throw RouteWriteError.deviceRevoked
        }
        routeController.recordTraffic(inboundBytes: inboundBytes, outboundBytes: outboundBytes)
    }

    @discardableResult
    public func commitCursorAfterViewApply(
        wsFromSeq: UInt64? = nil,
        agUiLastEventId: String? = nil,
        computerLastEventId: String? = nil,
        eventPermissionEpoch: UInt64,
        viewApplied: Bool
    ) -> Bool {
        guard stateMachine.isTrusted else {
            return false
        }
        return cursorStore.commitCursorAfterViewApply(
            wsFromSeq: wsFromSeq,
            agUiLastEventId: agUiLastEventId,
            computerLastEventId: computerLastEventId,
            eventPermissionEpoch: eventPermissionEpoch,
            viewApplied: viewApplied
        )
    }

    @discardableResult
    public func resumeWithTicket(
        ticketId: String,
        hostId: String,
        deviceId: String,
        hostKeyEpoch: UInt64,
        deviceEpoch: UInt64,
        permissionEpoch: UInt64,
        newNoiseHandshakeCompleted: Bool,
        connectionGeneration: UInt64,
        route: RemoteRouteKind,
        nowMs: Int64,
        sessionId: String,
        ssid: String? = nil,
        candidateAuthenticated: Bool = false,
        verifiedHostKeyMatchesPin: Bool = false
    ) throws -> ResumeTicket {
        lifecycleLock.lock()
        defer { lifecycleLock.unlock() }
        guard isEncryptedRemoteEnabled else {
            throw RemoteContinuityError.encryptedRemoteDisabled
        }
        return try stateMachine.withTrustLock {
            guard let binding = stateMachine.trustBindingSnapshotLocked() else {
                throw ResumeTicketError.ticketRevoked
            }
            guard binding.hostId == hostId,
                  binding.deviceId == deviceId,
                  binding.hostKeyEpoch == hostKeyEpoch,
                  binding.deviceEpoch == deviceEpoch,
                  binding.permissionEpoch == permissionEpoch else {
                throw ResumeTicketError.bindingMismatch
            }
            guard !routeController.isRevokedAssumingLocked else {
                throw RouteWriteError.deviceRevoked
            }
            let activeGeneration = routeController.activeGenerationAssumingLocked
            guard connectionGeneration > activeGeneration else {
                throw RouteWriteError.staleConnectionGeneration(
                    provided: connectionGeneration,
                    active: activeGeneration
                )
            }
            return try pinStore.withPinLock {
                let initialPin = pinStore.pinnedKeyLocked(for: binding.hostId)
                if let initialPin, initialPin.hostKeyEpoch != binding.hostKeyEpoch {
                    authenticatedGenerationState.binding = nil
                    throw ResumeTicketError.bindingMismatch
                }
                if route == .lanDirect {
                    if let reason = routeController.validateLanResumeCandidateAssumingLocked(
                        ssid: ssid,
                        candidateAuthenticated: candidateAuthenticated,
                        verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin,
                        nowMs: nowMs,
                        startDwellIfMissing: newNoiseHandshakeCompleted
                    ) {
                        throw RouteWriteError.lanRouteRejected(reason: reason)
                    }
                } else {
                    if !verifiedHostKeyMatchesPin {
                        routeController.resetLanDwellAssumingLocked()
                        throw RouteWriteError.routeRejected(reason: .hostKeyUnverified)
                    }
                    if !candidateAuthenticated {
                        routeController.resetLanDwellAssumingLocked()
                        throw RouteWriteError.routeRejected(reason: .candidateNotAuthenticated)
                    }
                    if routeController.rejectIfClockRollbackAssumingLocked(nowMs: nowMs) {
                        throw ResumeTicketError.clockRollbackDetected
                    }
                }
                return try resumeTicketStore.consumeAtomically(
                    ticketId: ticketId,
                    hostId: binding.hostId,
                    deviceId: binding.deviceId,
                    hostKeyEpoch: binding.hostKeyEpoch,
                    deviceEpoch: binding.deviceEpoch,
                    permissionEpoch: binding.permissionEpoch,
                    newNoiseHandshakeCompleted: newNoiseHandshakeCompleted,
                    nowMs: nowMs
                ) { validatedNowMs in
                    guard let liveBinding = stateMachine.trustBindingSnapshotLocked() else {
                        authenticatedGenerationState.binding = nil
                        throw ResumeTicketError.ticketRevoked
                    }
                    guard liveBinding.hostId == binding.hostId,
                          liveBinding.deviceId == binding.deviceId,
                          liveBinding.hostKeyEpoch == binding.hostKeyEpoch,
                          liveBinding.deviceEpoch == binding.deviceEpoch,
                          liveBinding.permissionEpoch == binding.permissionEpoch,
                          liveBinding.transportEpoch == binding.transportEpoch else {
                        authenticatedGenerationState.binding = nil
                        throw ResumeTicketError.bindingMismatch
                    }
                    let livePin = pinStore.pinnedKeyLocked(for: liveBinding.hostId)
                    guard livePin == initialPin else {
                        authenticatedGenerationState.binding = nil
                        throw ResumeTicketError.bindingMismatch
                    }
                    if let livePin, livePin.hostKeyEpoch != liveBinding.hostKeyEpoch {
                        authenticatedGenerationState.binding = nil
                        throw ResumeTicketError.bindingMismatch
                    }
                    try routeController.activateResumedRouteLocked(
                        route: route,
                        connectionGeneration: connectionGeneration,
                        nowMs: validatedNowMs,
                        ssid: ssid,
                        candidateAuthenticated: candidateAuthenticated,
                        verifiedHostKeyMatchesPin: verifiedHostKeyMatchesPin
                    )
                    recordAuthenticatedGenerationLocked(
                        generation: connectionGeneration,
                        binding: liveBinding,
                        pinnedHostKey: livePin
                    )
                    stateMachine.markLogicalSessionActiveLocked(sessionId: sessionId)
                    stateMachine.markSocketConnectedLocked(generation: connectionGeneration, route: route)
                }
            }
        }
    }

    public func canAutoRetry(request: RemoteRequestDescriptor) -> Bool {
        guard stateMachine.isTrusted else { return false }
        return RemoteRetryPolicy.canAutoRetry(request: request)
    }
}

private enum RemoteKeyEncoding {
    static let maxRemoteIdLength = 128
    static let p256UncompressedLength = 65
    static let x25519KeyLength = 32

    static func isValidRemoteIdentifier(_ value: String) -> Bool {
        let utf8 = value.utf8
        guard !utf8.isEmpty, utf8.count <= maxRemoteIdLength else { return false }
        return utf8.allSatisfy { byte in
            (byte >= 48 && byte <= 57)
                || (byte >= 65 && byte <= 90)
                || (byte >= 97 && byte <= 122)
                || byte == 45
                || byte == 95
                || byte == 46
                || byte == 58
        }
    }

    static func canonicalizeP256PublicKey(_ data: Data) -> Data? {
        let key: P256.Signing.PublicKey?
        if data.count == p256UncompressedLength {
            guard data.first == 0x04 else { return nil }
            key = try? P256.Signing.PublicKey(x963Representation: data)
        } else if data.count == 64 {
            key = try? P256.Signing.PublicKey(rawRepresentation: data)
        } else if data.count == 33 {
            key = try? P256.Signing.PublicKey(compressedRepresentation: data)
        } else {
            key = try? P256.Signing.PublicKey(derRepresentation: data)
        }
        guard let resolved = key else { return nil }
        let x963 = resolved.x963Representation
        guard x963.count == p256UncompressedLength, x963.first == 0x04 else { return nil }
        return x963
    }

    static func canonicalizeP256PublicKeyHex(_ hex: String) -> String? {
        guard let raw = Data(hexString: hex),
              let canonical = canonicalizeP256PublicKey(raw) else {
            return nil
        }
        return canonical.hexStringLowercased
    }

    static func isValidNoisePublicKey(_ data: Data) -> Bool {
        guard data.count == x25519KeyLength else { return false }
        return data.contains { $0 != 0 }
    }

    static func canonicalizeNoisePublicKeyHex(_ hex: String) -> String? {
        guard let raw = Data(hexString: hex),
              isValidNoisePublicKey(raw) else {
            return nil
        }
        return raw.hexStringLowercased
    }
}

private extension Data {
    init?(hexString: String) {
        let utf8 = Array(hexString.utf8)
        guard !utf8.isEmpty, utf8.count.isMultiple(of: 2) else {
            return nil
        }
        var bytes: [UInt8] = []
        bytes.reserveCapacity(utf8.count / 2)
        var index = 0
        while index < utf8.count {
            guard let high = Self.hexNibble(utf8[index]),
                  let low = Self.hexNibble(utf8[index + 1]) else {
                return nil
            }
            bytes.append((high << 4) | low)
            index += 2
        }
        self.init(bytes)
    }

    var hexStringLowercased: String {
        let digits: [Character] = [
            "0", "1", "2", "3", "4", "5", "6", "7",
            "8", "9", "a", "b", "c", "d", "e", "f"
        ]
        var result = String()
        result.reserveCapacity(count * 2)
        for byte in self {
            result.append(digits[Int(byte >> 4)])
            result.append(digits[Int(byte & 0x0F)])
        }
        return result
    }

    private static func hexNibble(_ byte: UInt8) -> UInt8? {
        switch byte {
        case 48...57:
            return byte - 48
        case 65...70:
            return byte - 55
        case 97...102:
            return byte - 87
        default:
            return nil
        }
    }
}
