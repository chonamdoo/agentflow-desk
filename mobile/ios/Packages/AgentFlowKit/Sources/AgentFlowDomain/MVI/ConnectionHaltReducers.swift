import Foundation

public enum PairingStage: Sendable, Equatable {
    case idle
    case scanned
    case hostCheck
    case qrSummary
    case scope
    case permissions
    case connecting
    case connected
    case failed(PairingFailureReason)

    public var isActive: Bool { self != .idle }

    public var isFailed: Bool {
        if case .failed = self { return true }
        return false
    }
}

/// Whether this device's APNs token reached the Desk. Only the server's answer sets `.registered`.
public enum PushRegistrationStatus: Sendable, Equatable {
    case notRegistered
    case registered
    case failed(String)
}

/// The host-check read of `/.well-known/afdesk/environment`.
public enum HostEnvironmentState: Sendable, Equatable {
    case idle
    case loading
    case loaded(HostEnvironment)
    case failed(String)
}

public struct ConnectionState: Sendable, Equatable {
    public var profiles: [RemoteHostProfile]
    public var activeProfileId: String? {
        didSet {
            if activeProfileId != oldValue {
                computerChanges &+= 1
                connectionGeneration &+= 1
                pairedGeneration &+= 1
                instanceId = UUID().uuidString
            }
        }
    }
    private var computerChanges: UInt64 = 0
    public private(set) var connectionGeneration: UInt64 = 0
    public private(set) var instanceId: String = UUID().uuidString

    public var computerKey: String {
        guard let activeProfile else { return "none-\(computerChanges)-\(pairedGeneration)-\(instanceId)" }
        return "\(activeProfile.id)\n\(activeProfile.environmentId ?? "")\n\(pairedGeneration)\n\(instanceId)"
    }

    public var vpnStatus: VpnInterfaceStatus
    public var health: ServerHealth?
    public var isCheckingHealth: Bool
    public var isPairing: Bool
    public var pairingInput: String
    public private(set) var deepLinkRevision: Int = 0
    public var pendingConfirmation: PendingPairingConfirmation?
    public var stage: PairingStage
    /// Set only after a failure that left the same QR safe to use again.
    public var pairingRetry: PairingRetry?
    public var pairingAttemptId: UInt64
    public private(set) var pairedGeneration: UInt64 = 0
    public var hasLoadedProfiles = false

    mutating func didReceiveDeepLink() {
        deepLinkRevision &+= 1
    }

    mutating func didPair() {
        pairedGeneration &+= 1
        connectionGeneration &+= 1
        instanceId = UUID().uuidString
    }

    mutating func bumpConnectionGeneration() {
        connectionGeneration &+= 1
        instanceId = UUID().uuidString
    }

    mutating func startNewPairingAttempt() {
        pairingAttemptId &+= 1
        isPairing = false
    }

    public var biometricRegistered: Bool
    public var notificationsAllowed: Bool?
    public var devices: [PairedDevice]
    public var serverPush: ServerPushStatus?
    public var pushRegistration: PushRegistrationStatus
    public var hostEnvironment: HostEnvironmentState
    public var devicesError: String?
    public var disconnectError: String?
    public var biometricRegistrationError: String?
    public var errorMessage: String?
    public var requiresRepair: Bool
    public var healthProbeGeneration: UInt64
    public var isSigningOut: Bool
    public var profileAction: HostProfileAction?
    public var profileActionError: String?

    public init(
        profiles: [RemoteHostProfile] = [],
        activeProfileId: String? = nil,
        vpnStatus: VpnInterfaceStatus = VpnInterfaceStatus(
            isConnected: false,
            hasUtunInterface: false,
            tailscaleIPv4: nil,
            interfaceNames: []
        ),
        health: ServerHealth? = nil,
        isCheckingHealth: Bool = false,
        isPairing: Bool = false,
        pairingInput: String = "",
        pendingConfirmation: PendingPairingConfirmation? = nil,
        stage: PairingStage = .idle,
        pairingRetry: PairingRetry? = nil,
        pairingAttemptId: UInt64 = 0,
        biometricRegistered: Bool = false,
        notificationsAllowed: Bool? = nil,
        devices: [PairedDevice] = [],
        serverPush: ServerPushStatus? = nil,
        pushRegistration: PushRegistrationStatus = .notRegistered,
        hostEnvironment: HostEnvironmentState = .idle,
        devicesError: String? = nil,
        disconnectError: String? = nil,
        biometricRegistrationError: String? = nil,
        errorMessage: String? = nil,
        requiresRepair: Bool = false,
        healthProbeGeneration: UInt64 = 0,
        isSigningOut: Bool = false,
        profileAction: HostProfileAction? = nil,
        profileActionError: String? = nil
    ) {
        self.profiles = profiles
        self.activeProfileId = activeProfileId
        self.vpnStatus = vpnStatus
        self.health = health
        self.isCheckingHealth = isCheckingHealth
        self.isPairing = isPairing
        self.pairingInput = pairingInput
        self.pendingConfirmation = pendingConfirmation
        self.stage = stage
        self.pairingRetry = pairingRetry
        self.pairingAttemptId = pairingAttemptId
        self.biometricRegistered = biometricRegistered
        self.notificationsAllowed = notificationsAllowed
        self.devices = devices
        self.serverPush = serverPush
        self.pushRegistration = pushRegistration
        self.hostEnvironment = hostEnvironment
        self.devicesError = devicesError
        self.disconnectError = disconnectError
        self.biometricRegistrationError = biometricRegistrationError
        self.errorMessage = errorMessage
        self.requiresRepair = requiresRepair
        self.healthProbeGeneration = healthProbeGeneration
        self.isSigningOut = isSigningOut
        self.profileAction = profileAction
        self.profileActionError = profileActionError
    }

    public var canChangeProfiles: Bool {
        profileAction == nil && !isSigningOut && !isPairing
    }

    public var isDisconnecting: Bool {
        if case .disconnect = profileAction { return true }
        return false
    }

    public var hasCheckedDevices: Bool {
        serverPush != nil || devicesError != nil || requiresRepair
    }

    public var shouldPollInForeground: Bool {
        activeProfile != nil && !requiresRepair
    }

    /// Whether the Desk holds this phone's biometric key; nil until the server says.
    public var currentDeviceBiometricKeyRegistered: Bool? {
        devices.first(where: \.isCurrent)?.biometricKeyRegistered
    }

    public var currentDeviceAllowedProjectIds: [String] {
        (devices.first(where: \.isCurrent)?.projectIds ?? [])
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
    }

    public var activeProfile: RemoteHostProfile? {
        guard let activeProfileId else { return profiles.first }
        return profiles.first(where: { $0.id == activeProfileId })
    }
}

public enum HostProfileAction: Sendable, Equatable {
    case select(String)
    case delete(String)
    case disconnect(String)
}

public enum ConnectionIntent: Sendable, Equatable {
    case load
    case loaded(profiles: [RemoteHostProfile], activeId: String?, vpn: VpnInterfaceStatus)
    case updatePairingInput(String)
    case clearPairingError
    case receiveDeepLinkURI(String)
    case submitPairingURI(String)
    case startManualPairing(host: String, credential: String)
    case confirmPendingPairing
    case hostCodeMatches
    case qrSummaryConfirmed
    case hostCodeMismatch
    case scopeAccepted
    case biometricRegistration(Bool)
    case biometricRegistrationFailed(String)
    case notificationsResolved(Bool)
    case finishPairing
    case cancelPendingPairing
    case dismissPairingResult
    case pairingSucceeded(RemoteHostProfile, attemptId: UInt64)
    case pairingFailed(PairingError, attemptId: UInt64)
    case retryPairing(now: Date)
    case selectProfile(String)
    case profileSelected(String)
    case deleteProfile(String)
    case profileDeleted(String, activeId: String?)
    case checkHealth
    case healthChecked(ServerHealth, generation: UInt64 = 0)
    case healthFailed(String, generation: UInt64 = 0)
    case profileActionFailed(String)
    case vpnUpdated(VpnInterfaceStatus)
    case loadDevices
    case devicesLoaded(DeviceDirectory)
    case devicesFailed(String)
    case hostEnvironmentLoaded(HostEnvironment, attemptId: UInt64)
    case hostEnvironmentFailed(PairingError, attemptId: UInt64)
    case pushRegistration(PushRegistrationStatus)
    case sessionUnauthorized
    case healthProbeUnauthorized(hostId: String, generation: UInt64)
    case disconnectThisDevice
    case disconnectFailed(String)
    case signOutThisDevice
    case signOutFailed(String)
    case disconnected(String)
}

public enum ConnectionEffect: Sendable, Equatable {
    case loadConnectionState
    case pairURI(String, attemptId: UInt64)
    case activateProfile(String)
    case removeProfile(String)
    case probeHealth(RemoteHostProfile, generation: UInt64)
    case fetchDevices
    case fetchHostEnvironment(URL, attemptId: UInt64)
    case registerPendingPush
    case disconnectCurrent(profileId: String)
    case signOutCurrent(profileId: String)
}

public struct ConnectionReducer: MviReducer {
    public init() {}

    public func reduce(
        state: ConnectionState,
        intent: ConnectionIntent
    ) -> ReduceResult<ConnectionState, ConnectionEffect> {
        var next = state
        switch intent {
        case .load:
            return ReduceResult(state: next, effects: [.loadConnectionState])

        case .loaded(let profiles, let activeId, let vpn):
            next.profiles = profiles
            next.hasLoadedProfiles = true
            next.activeProfileId = activeId
            next.vpnStatus = vpn
            if let active = next.activeProfile {
                next.isCheckingHealth = true
                next.healthProbeGeneration &+= 1
                return ReduceResult(state: next, effects: [.probeHealth(active, generation: next.healthProbeGeneration), .fetchDevices, .registerPendingPush])
            }
            return ReduceResult(state: next)

        case .updatePairingInput(let value):
            next.pairingInput = value
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .clearPairingError:
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .receiveDeepLinkURI(let rawURI):
            let trimmed = rawURI.trimmingCharacters(in: .whitespacesAndNewlines)
            next.startNewPairingAttempt()
            next.didReceiveDeepLink()
            next.pairingInput = trimmed
            next.biometricRegistrationError = nil
            next.errorMessage = nil
            guard !trimmed.isEmpty else {
                next.pendingConfirmation = nil
                next.pairingRetry = nil
                next.hostEnvironment = .idle
                next.stage = .idle
                return ReduceResult(state: next)
            }
            do {
                let payload = try PairingUriParser.parse(trimmed)
                let existing = matchingProfile(for: payload, in: next.profiles)
                next.pendingConfirmation = PendingPairingConfirmation(
                    rawURI: trimmed,
                    payload: payload,
                    existingProfile: existing
                )
                next.hostEnvironment = .idle
                next.stage = .scanned
            } catch {
                next.pendingConfirmation = nil
                next.pairingRetry = nil
                next.hostEnvironment = .idle
                next.stage = .idle
                next.errorMessage = error.localizedDescription
            }
            return ReduceResult(state: next)

        case .submitPairingURI(let uri):
            let trimmed = uri.trimmingCharacters(in: .whitespacesAndNewlines)
            next.startNewPairingAttempt()
            guard !trimmed.isEmpty else {
                next.errorMessage = "agentflow://pair 주소를 입력하세요."
                return ReduceResult(state: next)
            }
            do {
                let payload = try PairingUriParser.parse(trimmed)
                next.pendingConfirmation = PendingPairingConfirmation(
                    rawURI: trimmed,
                    payload: payload,
                    existingProfile: matchingProfile(for: payload, in: next.profiles)
                )
                next.hostEnvironment = .idle
                next.stage = .scanned
                next.biometricRegistrationError = nil
                next.errorMessage = nil
            } catch {
                next.errorMessage = error.localizedDescription
            }
            return ReduceResult(state: next)

        case .startManualPairing(let host, let credential):
            next.startNewPairingAttempt()
            do {
                let uri = try PairingUriParser.buildManualPairingURI(host: host, credential: credential)
                let payload = try PairingUriParser.parse(uri)
                let pending = PendingPairingConfirmation(
                    rawURI: uri,
                    payload: payload,
                    existingProfile: matchingProfile(for: payload, in: next.profiles)
                )
                next.pendingConfirmation = pending
                next.pairingRetry = nil
                next.biometricRegistrationError = nil
                next.errorMessage = nil
                if payload.bearerToken != nil, payload.pairingCode == nil {
                    next.hostEnvironment = .idle
                    next.stage = .connecting
                    next.isPairing = true
                    return ReduceResult(state: next, effects: [.pairURI(uri, attemptId: next.pairingAttemptId)])
                }
                next.stage = .hostCheck
                next.hostEnvironment = .loading
                return ReduceResult(state: next, effects: [.fetchHostEnvironment(payload.primaryURL, attemptId: next.pairingAttemptId)])
            } catch {
                next.errorMessage = error.localizedDescription
                return ReduceResult(state: next)
            }

        case .confirmPendingPairing:
            guard next.pendingConfirmation != nil, next.stage == .scanned else {
                return ReduceResult(state: next)
            }
            next.startNewPairingAttempt()
            next.stage = .hostCheck
            if let url = next.pendingConfirmation?.payload.primaryURL {
                next.hostEnvironment = .loading
                return ReduceResult(state: next, effects: [.fetchHostEnvironment(url, attemptId: next.pairingAttemptId)])
            }
            return ReduceResult(state: next)

        case .hostCodeMatches:
            guard next.stage == .hostCheck, let pending = next.pendingConfirmation else {
                return ReduceResult(state: next)
            }
            let hasQrEnv = !(pending.payload.environmentId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
            if hasQrEnv, case .loading = next.hostEnvironment {
                return ReduceResult(state: next)
            }
            next.stage = .qrSummary
            return ReduceResult(state: next)

        case .qrSummaryConfirmed:
            guard next.stage == .qrSummary else { return ReduceResult(state: next) }
            next.stage = .scope
            return ReduceResult(state: next)

        case .hostCodeMismatch:
            guard next.stage == .hostCheck else { return ReduceResult(state: next) }
            next.pendingConfirmation = nil
            next.pairingRetry = nil
            next.stage = .failed(.codeMismatch)
            return ReduceResult(state: next)

        case .scopeAccepted:
            guard next.stage == .scope else { return ReduceResult(state: next) }
            next.biometricRegistrationError = nil
            next.errorMessage = nil
            next.stage = .permissions
            return ReduceResult(state: next)

        case .biometricRegistration(let registered):
            next.biometricRegistered = registered
            if registered {
                next.biometricRegistrationError = nil
                next.errorMessage = nil
            }
            return ReduceResult(state: next)

        case .biometricRegistrationFailed(let message):
            next.biometricRegistered = false
            next.biometricRegistrationError = message
            next.errorMessage = message
            return ReduceResult(state: next)

        case .notificationsResolved(let allowed):
            next.notificationsAllowed = allowed
            return ReduceResult(state: next)

        case .finishPairing:
            guard let pending = next.pendingConfirmation, next.stage == .permissions else {
                return ReduceResult(state: next)
            }
            next.stage = .connecting
            next.isPairing = true
            next.biometricRegistrationError = nil
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.pairURI(pending.rawURI, attemptId: next.pairingAttemptId)])

        case .cancelPendingPairing:
            next.startNewPairingAttempt()
            next.pendingConfirmation = nil
            next.pairingRetry = nil
            next.pairingInput = ""
            next.hostEnvironment = .idle
            next.biometricRegistrationError = nil
            next.errorMessage = nil
            next.stage = .idle
            return ReduceResult(state: next)

        case .dismissPairingResult:
            next.startNewPairingAttempt()
            next.pendingConfirmation = nil
            next.pairingRetry = nil
            next.pairingInput = ""
            next.hostEnvironment = .idle
            next.biometricRegistrationError = nil
            next.stage = .idle
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .pairingSucceeded(let profile, let attemptId):
            guard attemptId == next.pairingAttemptId else {
                return ReduceResult(state: next)
            }
            next.didPair()
            next.startNewPairingAttempt()
            next.pairingInput = ""
            next.pendingConfirmation = nil
            next.pairingRetry = nil
            next.stage = .connected
            if let index = next.profiles.firstIndex(where: { $0.id == profile.id }) {
                next.profiles[index] = profile
            } else {
                next.profiles.insert(profile, at: 0)
            }
            next.activeProfileId = profile.id
            return Self.startUsingActiveProfile(next)

        case .pairingFailed(let failure, let attemptId):
            guard attemptId == next.pairingAttemptId else {
                return ReduceResult(state: next)
            }
            next.startNewPairingAttempt()
            next.pairingRetry = failure.canRetrySameQr ? next.pendingConfirmation.map(PairingRetry.exchange) : nil
            next.pendingConfirmation = nil
            next.errorMessage = nil
            next.stage = .failed(failure.reason)
            return ReduceResult(state: next)

        case .retryPairing(let now):
            guard case .failed = next.stage, let retry = next.pairingRetry else {
                return ReduceResult(state: next)
            }
            next.startNewPairingAttempt()
            next.pairingRetry = nil
            let confirmation = retry.confirmation
            guard !confirmation.payload.isExpired(at: now) else {
                next.stage = .failed(.ticketExpired)
                return ReduceResult(state: next)
            }
            next.pendingConfirmation = confirmation
            next.errorMessage = nil
            switch retry {
            case .recheckHost:
                next.stage = .hostCheck
                next.hostEnvironment = .loading
                return ReduceResult(state: next, effects: [.fetchHostEnvironment(confirmation.payload.primaryURL, attemptId: next.pairingAttemptId)])
            case .exchange:
                next.stage = .connecting
                next.isPairing = true
                return ReduceResult(state: next, effects: [.pairURI(confirmation.rawURI, attemptId: next.pairingAttemptId)])
            }

        case .selectProfile(let id):
            guard next.canChangeProfiles,
                  next.activeProfile?.id != id,
                  next.profiles.contains(where: { $0.id == id }) else {
                return ReduceResult(state: next)
            }
            next.profileAction = .select(id)
            next.profileActionError = nil
            return ReduceResult(state: next, effects: [.activateProfile(id)])

        case .profileSelected(let id):
            guard next.profileAction == .select(id) else { return ReduceResult(state: next) }
            next.profileAction = nil
            next.pendingConfirmation = nil
            next.pairingRetry = nil
            next.stage = .idle
            next.isPairing = false
            next.activeProfileId = id
            return Self.startUsingActiveProfile(next)

        case .deleteProfile(let id):
            guard next.canChangeProfiles, next.profiles.contains(where: { $0.id == id }) else {
                return ReduceResult(state: next)
            }
            next.profileAction = .delete(id)
            next.profileActionError = nil
            return ReduceResult(state: next, effects: [.removeProfile(id)])

        case .profileDeleted(let id, let activeId):
            guard next.profileAction == .delete(id) else { return ReduceResult(state: next) }
            let previousId = next.activeProfile?.id
            next.profileAction = nil
            next.profiles.removeAll { $0.id == id }
            next.activeProfileId = activeId
            return next.activeProfile?.id == previousId
                ? ReduceResult(state: next)
                : Self.startUsingActiveProfile(next)

        case .checkHealth:
            guard let active = next.activeProfile else {
                next.errorMessage = "연결된 호스트가 없습니다."
                return ReduceResult(state: next)
            }
            next.isCheckingHealth = true
            next.errorMessage = nil
            next.healthProbeGeneration &+= 1
            return ReduceResult(state: next, effects: [.probeHealth(active, generation: next.healthProbeGeneration)])

        case .healthChecked(let health, let generation):
            guard generation == next.healthProbeGeneration else {
                return ReduceResult(state: next)
            }
            next.isCheckingHealth = false
            next.health = health
            if !next.requiresRepair {
                next.errorMessage = nil
            }
            return ReduceResult(state: next)

        case .healthFailed(let message, let generation):
            guard generation == next.healthProbeGeneration else {
                return ReduceResult(state: next)
            }
            next.isCheckingHealth = false
            next.health = nil
            next.errorMessage = message
            return ReduceResult(state: next)

        case .profileActionFailed(let message):
            next.profileAction = nil
            next.profileActionError = message
            return ReduceResult(state: next)

        case .vpnUpdated(let status):
            next.vpnStatus = status
            return ReduceResult(state: next)

        case .loadDevices:
            guard next.activeProfile != nil else { return ReduceResult(state: next) }
            next.devicesError = nil
            return ReduceResult(state: next, effects: [.fetchDevices])

        case .devicesLoaded(let directory):
            next.devices = directory.devices
            next.serverPush = directory.push
            next.devicesError = nil
            return ReduceResult(state: next)

        case .hostEnvironmentLoaded(let environment, let attemptId):
            guard attemptId == next.pairingAttemptId else {
                return ReduceResult(state: next)
            }
            let qrEnv = next.pendingConfirmation?.payload.environmentId?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let probedEnv = environment.environmentId?
                .trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            if !qrEnv.isEmpty, !probedEnv.isEmpty, probedEnv != qrEnv {
                next.startNewPairingAttempt()
                next.hostEnvironment = .failed(PairingFailureReason.environmentMismatch.titleKo)
                next.pendingConfirmation = nil
                next.pairingRetry = nil
                next.stage = .failed(.environmentMismatch)
                return ReduceResult(state: next)
            }
            next.hostEnvironment = .loaded(environment)
            return ReduceResult(state: next)

        case .hostEnvironmentFailed(let failure, let attemptId):
            guard attemptId == next.pairingAttemptId else {
                return ReduceResult(state: next)
            }
            next.hostEnvironment = .failed(failure.reason.titleKo)
            guard failure.reason.isHostReachabilityFailure,
                  Self.stagesBeforeExchange.contains(next.stage),
                  let pending = next.pendingConfirmation else {
                return ReduceResult(state: next)
            }
            next.pairingRetry = .recheckHost(pending)
            next.pendingConfirmation = nil
            next.stage = .failed(failure.reason)
            return ReduceResult(state: next)

        case .pushRegistration(let status):
            next.pushRegistration = status
            return ReduceResult(state: next)

        case .sessionUnauthorized:
            next.requiresRepair = true
            next.bumpConnectionGeneration()
            next.healthProbeGeneration &+= 1
            next.isCheckingHealth = false
            next.isSigningOut = false
            next.health = nil
            next.errorMessage = "세션 인증이 만료되었거나 해제되었습니다. 기기를 다시 연결해 주세요."
            return ReduceResult(state: next)

        case .healthProbeUnauthorized(let hostId, let generation):
            guard generation == next.healthProbeGeneration,
                  next.activeProfile?.id == hostId else {
                return ReduceResult(state: next)
            }
            next.requiresRepair = true
            next.bumpConnectionGeneration()
            next.healthProbeGeneration &+= 1
            next.isCheckingHealth = false
            next.isSigningOut = false
            next.health = nil
            next.errorMessage = "세션 인증이 만료되었거나 해제되었습니다. 기기를 다시 연결해 주세요."
            return ReduceResult(state: next)

        case .devicesFailed(let message):
            next.devicesError = message
            return ReduceResult(state: next)

        case .disconnectThisDevice:
            guard let active = next.activeProfile, next.canChangeProfiles else { return ReduceResult(state: next) }
            next.profileAction = .disconnect(active.id)
            next.disconnectError = nil
            return ReduceResult(state: next, effects: [.disconnectCurrent(profileId: active.id)])

        case .disconnectFailed(let message):
            next.profileAction = nil
            next.disconnectError = message
            return ReduceResult(state: next)

        case .signOutThisDevice:
            guard let active = next.activeProfile, next.canChangeProfiles else { return ReduceResult(state: next) }
            next.isSigningOut = true
            next.disconnectError = nil
            return ReduceResult(state: next, effects: [.signOutCurrent(profileId: active.id)])

        case .signOutFailed(let message):
            next.isSigningOut = false
            next.disconnectError = message
            return ReduceResult(state: next)

        case .disconnected(let id):
            let previousId = next.activeProfile?.id
            next.profileAction = nil
            next.isSigningOut = false
            next.disconnectError = nil
            next.profiles.removeAll { $0.id == id }
            guard previousId == id else { return ReduceResult(state: next) }
            next.bumpConnectionGeneration()
            next.activeProfileId = next.profiles.first?.id
            return Self.startUsingActiveProfile(next)
        }
    }

    private static func startUsingActiveProfile(
        _ state: ConnectionState
    ) -> ReduceResult<ConnectionState, ConnectionEffect> {
        var next = state
        next.health = nil
        next.isCheckingHealth = false
        next.biometricRegistrationError = nil
        next.errorMessage = nil
        next.requiresRepair = false
        next.devices = []
        next.devicesError = nil
        next.disconnectError = nil
        next.serverPush = nil
        next.pushRegistration = .notRegistered
        next.healthProbeGeneration &+= 1
        guard let active = next.activeProfile else { return ReduceResult(state: next) }
        next.isCheckingHealth = true
        return ReduceResult(state: next, effects: [.probeHealth(active, generation: next.healthProbeGeneration), .fetchDevices, .registerPendingPush])
    }

    private static let stagesBeforeExchange: [PairingStage] = [.hostCheck, .qrSummary, .scope, .permissions]

    public static func shouldCommitPairing(state: ConnectionState, attemptId: UInt64) -> Bool {
        state.pairingAttemptId == attemptId && !state.stage.isFailed
    }

    private func matchingProfile(
        for payload: PairingPayload,
        in profiles: [RemoteHostProfile]
    ) -> RemoteHostProfile? {
        let canonicalId = payload.canonicalProfileId
        return profiles.first {
            $0.id == canonicalId || RemoteHostProfile.canonicalProfileId(for: $0.baseURL) == canonicalId
        }
    }
}

public struct GlobalHaltState: Sendable, Equatable {
    public enum ReleaseStep: Sendable, Equatable {
        case idle
        case step1Review
        case step2Biometric
    }

    public var estop: EstopState
    public var releaseStep: ReleaseStep
    public var isSubmitting: Bool
    public var errorMessage: String?
    public var statusError: String?
    /// False until the server has answered once; `estop` is a placeholder before that.
    public var statusKnown: Bool

    public init(
        estop: EstopState = .inactive,
        releaseStep: ReleaseStep = .idle,
        isSubmitting: Bool = false,
        errorMessage: String? = nil,
        statusError: String? = nil,
        statusKnown: Bool = false
    ) {
        self.statusKnown = statusKnown
        self.estop = estop
        self.releaseStep = releaseStep
        self.isSubmitting = isSubmitting
        self.errorMessage = errorMessage
        self.statusError = statusError
    }
}

public enum GlobalHaltIntent: Sendable, Equatable {
    case refresh
    case engage(reason: String)
    case beginReleaseStep1
    case advanceReleaseStep2
    case confirmRelease
    case cancelRelease
    case resetForConnectionChange
    case statusLoaded(EstopState)
    case statusFailed(String)
    case updated(EstopState)
    case failed(String)
}

public enum GlobalHaltEffect: Sendable, Equatable {
    case fetchEstop
    case engageEstop(reason: String)
    case releaseEstop
}

public struct GlobalHaltReducer: MviReducer {
    public init() {}

    public func reduce(
        state: GlobalHaltState,
        intent: GlobalHaltIntent
    ) -> ReduceResult<GlobalHaltState, GlobalHaltEffect> {
        var next = state
        switch intent {
        case .refresh:
            return ReduceResult(state: next, effects: [.fetchEstop])

        case .engage(let reason):
            next.isSubmitting = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.engageEstop(reason: reason)])

        case .beginReleaseStep1:
            guard next.estop.active else { return ReduceResult(state: next) }
            next.releaseStep = .step1Review
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .advanceReleaseStep2:
            guard next.releaseStep == .step1Review else { return ReduceResult(state: next) }
            next.releaseStep = .step2Biometric
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .confirmRelease:
            guard next.releaseStep == .step2Biometric else {
                next.errorMessage = "1단계 해제 의사 확인을 먼저 끝내 주세요."
                return ReduceResult(state: next)
            }
            next.isSubmitting = true
            next.errorMessage = nil
            return ReduceResult(state: next, effects: [.releaseEstop])

        case .cancelRelease:
            guard !next.isSubmitting else { return ReduceResult(state: next) }
            next.releaseStep = .idle
            next.errorMessage = nil
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            return ReduceResult(state: GlobalHaltState())

        case .statusLoaded(let estop):
            guard !next.isSubmitting else { return ReduceResult(state: next) }
            if estop.active != next.estop.active || estop.estopEpoch != next.estop.estopEpoch {
                next.releaseStep = .idle
                next.errorMessage = nil
            }
            next.estop = estop
            next.statusKnown = true
            next.statusError = nil
            return ReduceResult(state: next)

        case .statusFailed(let message):
            guard !next.isSubmitting else { return ReduceResult(state: next) }
            next.statusError = message
            return ReduceResult(state: next)

        case .updated(let estop):
            next.estop = estop
            next.statusKnown = true
            next.isSubmitting = false
            next.releaseStep = .idle
            next.errorMessage = nil
            next.statusError = nil
            return ReduceResult(state: next)

        case .failed(let message):
            next.isSubmitting = false
            next.errorMessage = message
            return ReduceResult(state: next)
        }
    }
}
