import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Observation
import SwiftUI
#if canImport(UIKit)
import UIKit
#elseif canImport(AppKit)
import AppKit
#endif

public enum LiveSurfacePresentation: Sendable, Equatable {
    case hidden
    case devices
    case mirror
}

public enum LiveSurfaceCoordinateMapper {
    public static func map(
        point: CGPoint,
        in size: CGSize,
        rotated: Bool
    ) -> LiveSurfaceNormalizedPoint {
        guard size.width > 0, size.height > 0 else {
            return LiveSurfaceNormalizedPoint(x: 0, y: 0)
        }
        let u = clamp(Double(point.x / size.width))
        let v = clamp(Double(point.y / size.height))
        if rotated {
            return LiveSurfaceNormalizedPoint(x: clamp(v), y: clamp(1.0 - u))
        }
        return LiveSurfaceNormalizedPoint(x: u, y: v)
    }

    private static func clamp(_ value: Double) -> Double {
        guard value.isFinite else { return 0 }
        return min(1.0, max(0.0, value))
    }
}

@MainActor
@Observable
public final class LiveSurfaceMirrorViewModel {
    public private(set) var capabilities = LiveSurfaceCapabilities()
    public private(set) var surfaces: [LiveSurfaceSummary] = []
    public private(set) var activeSurfaceId: String?
    public private(set) var frameAckState = LiveSurfaceFrameAckState()
    public private(set) var latestFrameData: Data?
    public private(set) var latestGeometry: LiveSurfaceGeometry?
    public private(set) var presentation = LiveSurfacePresentation.hidden
    public private(set) var deviceList = LiveSurfaceDeviceList.loading
    public private(set) var openingChoice: LiveSurfaceChoice?
    public private(set) var isShowingTextInput = false
    public private(set) var statusToast: String?
    public private(set) var errorMessage: String?
    public private(set) var isConnecting = false
    public private(set) var isAuthRevoked = false
    public private(set) var holdsLocalControlLease = false
    public private(set) var sessionScope: MobileScope?
    public private(set) var pendingTextInputId: String?
    public private(set) var rotatedSurfaceIds: Set<String> = []
    public private(set) var stoppingSurfaceId: String?
    public private(set) var pendingPowerOffSurface: LiveSurfaceSummary?
    public private(set) var poweringOffSurfaceId: String?

    public var textInputDraft = ""

    private static let terminalErrorCodes: Set<String> = [
        LiveSurfaceContract.errorNotFound,
        LiveSurfaceContract.errorClosed,
        "surface_closed",
        "surface_deleted",
        LiveSurfaceContract.errorSessionNotFound,
        LiveSurfaceContract.errorForbidden,
        LiveSurfaceContract.errorMobileReadonly,
        LiveSurfaceContract.errorUnauthorized,
        LiveSurfaceContract.errorForbiddenOrigin,
        LiveSurfaceContract.errorViewerLimit,
        LiveSurfaceContract.errorTicketInvalid,
        "http_401",
        "http_403",
        "http_404",
        "http_409",
        "401",
        "403",
        "404",
        "409"
    ]

    private static let authRevokedErrorCodes: Set<String> = [
        LiveSurfaceContract.errorForbidden,
        LiveSurfaceContract.errorMobileReadonly,
        LiveSurfaceContract.errorUnauthorized,
        LiveSurfaceContract.errorForbiddenOrigin,
        "http_401",
        "http_403",
        "401",
        "403"
    ]

    private static let idleSurfaceRemovalSeconds = 2.5
    private static let controlReleaseGraceNanoseconds: UInt64 = 150_000_000

    private let reconnectSleep: @Sendable (Double) async -> Void
    private var activeSessionId: String?
    private var activeContextKey: String?
    private var contextGeneration: UInt64 = 0
    private var returnsToDevices = false
    private var reopenChoice: LiveSurfaceChoice?
    private var hasLiveFeed = false
    private var needsResumeOnLive = false
    private var loadGeneration: UInt64 = 0
    private var socketGeneration: UInt64 = 0
    private var socketTask: Task<Void, Never>?
    private var webSocketTask: (any LiveSurfaceWebSocketTask)?
    private var activeClient: (any LiveSurfaceClientProtocol)?
    private var inputCounter: UInt64 = 0
    private var droppedSinceLastAck: UInt64 = 0
    private enum PendingControlAction: Equatable {
        case key(LiveSurfaceKey)
        case openTextInput
    }

    private var pendingControlClaimId: String?
    private var pendingControlClaimPrevEpoch: UInt64?
    private var pendingControlAction: PendingControlAction?
    private var releasingTextInputId: String?
    private var localControlEpoch: UInt64?
    private var pausedForBackground = false

    public init(
        reconnectSleep: @escaping @Sendable (Double) async -> Void = { seconds in
            try? await Task.sleep(for: .milliseconds(Int((seconds * 1000).rounded())))
        }
    ) {
        self.reconnectSleep = reconnectSleep
    }

    public var activeSurface: LiveSurfaceSummary? {
        if let activeSurfaceId, let found = surfaces.first(where: { $0.surfaceId == activeSurfaceId }) {
            return found
        }
        return surfaces.first
    }

    public var isShowingOverlay: Bool {
        presentation == .mirror
    }

    public var isPresented: Bool {
        presentation != .hidden
    }

    public var closesToDevices: Bool {
        returnsToDevices
    }

    public var canOpenDevices: Bool {
        capabilities.isReported && !isAuthRevoked && activeSessionId != nil
    }

    public var choices: [LiveSurfaceChoice] {
        LiveSurfaceChoice.all(
            surfaces: surfaces,
            devices: deviceList,
            capabilities: capabilities,
            isReadonly: isReadonly
        )
    }

    public var isReadonly: Bool {
        sessionScope != .standard
    }

    public var isInputLocked: Bool {
        guard let surface = activeSurface, surface.canControl, !isAuthRevoked else { return true }
        return !capabilities.allowsRemoteControl(kind: surface.kind, scope: sessionScope)
    }

    public var isMissingControlTool: Bool {
        !isReadonly && !capabilities.remoteControl
    }

    public func displayName(of surface: LiveSurfaceSummary) -> String {
        deviceList.name(of: surface)
    }

    public func isActive(_ choice: LiveSurfaceChoice) -> Bool {
        guard choice.isOpen, let surface = activeSurface else { return false }
        return choice.matches(surface, in: deviceList)
    }

    public func statusText(of choice: LiveSurfaceChoice) -> String {
        if openingChoice?.id == choice.id { return "연결 중" }
        switch choice.availability {
        case .unavailable:
            return choice.targetId == nil ? "꺼짐" : "제한됨"
        case .closed:
            return choice.requiresBoot ? "꺼짐 · 켜기" : "눌러서 열기"
        case .open:
            guard let surface = surfaces.first(where: { $0.surfaceId == choice.surfaceId }) else { return "열림" }
            if surface.state == .starting { return "켜는 중" }
            if surface.state == .reconnecting { return "연결 중" }
            if isReadonly || !surface.canControl { return "보기만" }
            switch surface.controlOwner {
            case .agent: return "AI가 다루는 중"
            case .user where holdsLocalControlLease && surface.surfaceId == activeSurfaceId: return "내가 다루는 중"
            case .user, .none, .unknown: return "열림"
            }
        }
    }

    public var isControllingLocally: Bool {
        activeSurface?.controlOwner == .user && holdsLocalControlLease
    }

    public var isAwaitingTextAck: Bool {
        pendingTextInputId != nil
    }

    public var isAwaitingControlClaim: Bool {
        pendingControlClaimId != nil
    }

    public func clearErrorMessage() {
        errorMessage = nil
    }

    public var canDisplayChip: Bool {
        capabilities.surface && !isAuthRevoked && !surfaces.isEmpty
    }

    public var isActiveSurfaceRotated: Bool {
        guard let surfaceId = activeSurface?.surfaceId else { return false }
        return rotatedSurfaceIds.contains(surfaceId)
    }

    public var statusDot: NaraLiveActivityDot {
        guard let surface = activeSurface else { return .disconnected }
        if surface.state.isTerminal { return .disconnected }
        if surface.state == .starting || surface.state == .reconnecting || isConnecting { return .reconnecting }
        return .live
    }

    public var activeDeviceName: String? {
        activeSurface.map(displayName(of:))
    }

    public func toggleRotation() {
        guard let surfaceId = activeSurface?.surfaceId else { return }
        if rotatedSurfaceIds.contains(surfaceId) {
            rotatedSurfaceIds.remove(surfaceId)
        } else {
            rotatedSurfaceIds.insert(surfaceId)
        }
        statusToast = "화면을 회전했어요"
    }

    public func reloadStream(client: (any LiveSurfaceClientProtocol)?) {
        guard let surface = activeSurface, let client else { return }
        statusToast = "화면을 다시 불러오는 중이에요"
        connect(surface: surface, client: client)
    }

    public func stopActiveSurface(client: (any LiveSurfaceClientProtocol)?) async {
        guard !isReadonly,
              let client,
              let surface = activeSurface,
              stoppingSurfaceId == nil,
              poweringOffSurfaceId == nil else {
            return
        }
        let surfaceId = surface.surfaceId
        let generation = contextGeneration
        let expectedSessionId = activeSessionId
        stoppingSurfaceId = surfaceId
        defer {
            if contextGeneration == generation, stoppingSurfaceId == surfaceId {
                stoppingSurfaceId = nil
            }
        }
        do {
            try await client.deleteSurface(surfaceId: surfaceId)
        } catch {
            guard contextGeneration == generation, activeSessionId == expectedSessionId else { return }
            if Self.isAlreadyClosedError(error) {
                finishStoppingSurface(surfaceId: surfaceId, expectedGeneration: generation, client: client)
                return
            }
            if Self.isAuthRevokedError(error) {
                isAuthRevoked = true
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                resetSurfaceInteractionState()
                latestGeometry = nil
                errorMessage = "이 실행 화면을 볼 권한이 없어요."
                leaveMirror()
                return
            }
            errorMessage = "미러링을 종료하지 못했어요."
            if contextGeneration == generation, stoppingSurfaceId == surfaceId {
                stoppingSurfaceId = nil
            }
            await refreshSurfaces(client: client)
            return
        }
        guard contextGeneration == generation, activeSessionId == expectedSessionId else { return }
        finishStoppingSurface(surfaceId: surfaceId, expectedGeneration: generation, client: client)
    }

    public func canPowerOffActiveDevice(client: (any LiveSurfaceClientProtocol)?) -> Bool {
        guard !isReadonly,
              client is any LiveSurfaceDevicePowerClientProtocol,
              stoppingSurfaceId == nil,
              poweringOffSurfaceId == nil,
              let surface = activeSurface,
              !surface.state.isTerminal,
              surface.state != .starting,
              let serial = deviceList.runningSerial(for: surface) else {
            return false
        }
        return LiveSurfaceDevice.canShutdown(kind: surface.kind, deviceId: serial)
    }

    public var powerOffAlert: NaraAlertModel? {
        guard let surface = pendingPowerOffSurface else { return nil }
        let name = displayName(of: surface)
        return NaraAlertModel(
            id: "live-surface-power-off-\(surface.surfaceId)",
            title: "\(name) 전원을 끌까요?",
            message: "기기의 전원이 꺼지고 현재 미러링도 닫혀요. 대화 초안은 그대로 남아요.",
            primaryLabel: "전원 끄기",
            secondaryLabel: "취소"
        )
    }

    public func requestPowerOffConfirmation(client: (any LiveSurfaceClientProtocol)?) {
        guard canPowerOffActiveDevice(client: client), let surface = activeSurface else { return }
        pendingPowerOffSurface = surface
    }

    public func cancelPowerOff() {
        pendingPowerOffSurface = nil
    }

    public func confirmPowerOff(client: (any LiveSurfaceClientProtocol)?) async {
        guard !isReadonly,
              let surface = pendingPowerOffSurface,
              let client,
              let powerClient = client as? any LiveSurfaceDevicePowerClientProtocol,
              stoppingSurfaceId == nil,
              poweringOffSurfaceId == nil else {
            pendingPowerOffSurface = nil
            return
        }
        let surfaceId = surface.surfaceId
        let generation = contextGeneration
        let expectedSessionId = activeSessionId
        pendingPowerOffSurface = nil
        poweringOffSurfaceId = surfaceId
        defer {
            if poweringOffSurfaceId == surfaceId {
                poweringOffSurfaceId = nil
            }
        }
        await refreshDevices(client: client)
        guard activeSessionId == expectedSessionId else { return }
        guard let serial = deviceList.runningSerial(for: surface),
              LiveSurfaceDevice.canShutdown(kind: surface.kind, deviceId: serial) else {
            errorMessage = LiveSurfaceOpenCopy.powerOffFailed
            return
        }
        do {
            try await powerClient.shutdownDevice(platform: surface.kind, deviceId: serial)
        } catch {
            guard activeSessionId == expectedSessionId else { return }
            if Self.isSessionAuthLostError(error) {
                isAuthRevoked = true
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                pendingPowerOffSurface = nil
                resetSurfaceInteractionState()
                latestGeometry = nil
                errorMessage = "이 실행 화면을 볼 권한이 없어요."
                leaveMirror()
                return
            }
            if Self.isPowerOffPolicyDeniedError(error) {
                errorMessage = LiveSurfaceOpenCopy.powerOffForbidden
                return
            }
            errorMessage = LiveSurfaceOpenCopy.powerOffFailed
            return
        }
        guard activeSessionId == expectedSessionId else { return }
        do {
            try await client.deleteSurface(surfaceId: surfaceId)
        } catch where Self.isAlreadyClosedError(error) {
        } catch {
        }
        guard activeSessionId == expectedSessionId else { return }
        if contextGeneration == generation {
            finishStoppingSurface(
                surfaceId: surfaceId,
                expectedGeneration: generation,
                toast: LiveSurfaceOpenCopy.powerOffSucceeded,
                client: client
            )
        } else {
            loadGeneration &+= 1
            rotatedSurfaceIds.remove(surfaceId)
            surfaces.removeAll { $0.surfaceId == surfaceId }
            if activeSurfaceId == surfaceId {
                activeSurfaceId = surfaces.first?.surfaceId
            }
            statusToast = LiveSurfaceOpenCopy.powerOffSucceeded
        }
        await refreshDevices(client: client)
    }

    private func finishStoppingSurface(
        surfaceId: String,
        expectedGeneration: UInt64,
        toast: String = "미러링을 종료했어요",
        client: any LiveSurfaceClientProtocol
    ) {
        guard contextGeneration == expectedGeneration else { return }
        loadGeneration &+= 1
        if pendingPowerOffSurface?.surfaceId == surfaceId {
            pendingPowerOffSurface = nil
        }
        rotatedSurfaceIds.remove(surfaceId)
        surfaces.removeAll { $0.surfaceId == surfaceId }
        guard activeSurfaceId == nil || activeSurfaceId == surfaceId else { return }
        disconnect()
        activeSurfaceId = nil
        if let next = activeSurface {
            switchToSurface(next, resetRotation: true)
            statusToast = toast
            if isShowingOverlay {
                connect(surface: next, client: client)
            }
        } else {
            activeSurfaceId = nil
            resetSurfaceInteractionState()
            latestGeometry = nil
            errorMessage = nil
            if returnsToDevices {
                leaveMirror()
            } else {
                dismiss(client: client)
            }
        }
    }

    private func resetSurfaceInteractionState() {
        clearFrameAndPendingState()
        frameAckState = LiveSurfaceFrameAckState()
        droppedSinceLastAck = 0
        isShowingTextInput = false
        textInputDraft = ""
    }

    private func switchToSurface(_ surface: LiveSurfaceSummary, resetRotation: Bool) {
        disconnect()
        activeSurfaceId = surface.surfaceId
        pendingPowerOffSurface = nil
        resetSurfaceInteractionState()
        if resetRotation {
            rotatedSurfaceIds.remove(surface.surfaceId)
        }
        latestGeometry = surface.geometry
    }

    public var canCaptureCurrentFrame: Bool {
        guard !isReadonly, let surface = activeSurface, latestFrameData != nil, !isInputLocked else { return false }
        return surface.state == .live
    }

    public var chipText: String {
        LiveSurfaceMirrorCopy.chipText(
            surfaces: surfaces.map { $0.renamed(displayName(of: $0)) },
            active: activeSurface.map { $0.renamed(displayName(of: $0)) }
        )
    }

    public func canControlActiveSurface() -> Bool {
        guard let surface = activeSurface else { return false }
        guard !isReadonly, !isAuthRevoked, surface.canControl else { return false }
        guard !surface.isSensitivePaused, !surface.isDeviceLockedPaused else { return false }
        guard hasLiveFeed, surface.state == .live else { return false }
        return capabilities.allowsRemoteControl(kind: surface.kind, scope: sessionScope)
    }

    private func blockedControlMessage(_ surface: LiveSurfaceSummary) -> String {
        if surface.isDeviceLockedPaused { return "기기가 잠겨 있어요." }
        return isInputLocked ? "이 기기에서는 보기만 할 수 있어요" : "화면이 나오면 다시 눌러 주세요"
    }

    public func setCaptureToast(_ message: String) {
        statusToast = message
    }

    private func clearPendingControlClaim() {
        pendingControlClaimId = nil
        pendingControlClaimPrevEpoch = nil
        pendingControlAction = nil
    }

    private func clearLocalControlLease(preservePendingTextInput: Bool = false) {
        holdsLocalControlLease = false
        clearPendingControlClaim()
        localControlEpoch = nil
        if !preservePendingTextInput {
            pendingTextInputId = nil
            releasingTextInputId = nil
        }
        isShowingTextInput = false
    }

    private func clearFrameAndPendingState() {
        latestFrameData = nil
        pendingTextInputId = nil
        releasingTextInputId = nil
        clearLocalControlLease()
    }

    private static func isTerminalTicketError(_ error: Error) -> Bool {
        if case DomainError.unauthorized = error {
            return true
        }
        if case DomainError.serverRefused(let code, _) = error {
            return terminalErrorCodes.contains(code.lowercased())
        }
        return false
    }

    private static func isAuthRevokedError(_ error: Error) -> Bool {
        if case DomainError.unauthorized = error {
            return true
        }
        if case DomainError.serverRefused(let code, _) = error {
            return authRevokedErrorCodes.contains(code.lowercased())
        }
        return false
    }

    private static func isSessionAuthLostError(_ error: Error) -> Bool {
        if case DomainError.unauthorized = error {
            return true
        }
        if case DomainError.serverRefused(let code, _) = error {
            let lowered = code.lowercased()
            return lowered == LiveSurfaceContract.errorUnauthorized
                || lowered == "token_revoked"
                || lowered == "sign_in_required"
                || lowered == "http_401"
                || lowered == "401"
        }
        return false
    }

    private static func isPowerOffPolicyDeniedError(_ error: Error) -> Bool {
        if case DomainError.serverRefused(let code, _) = error {
            let lowered = code.lowercased()
            return lowered == LiveSurfaceContract.errorForbidden
                || lowered == LiveSurfaceContract.errorMobileReadonly
                || lowered == "readonly_forbidden"
                || lowered == "http_403"
                || lowered == "403"
        }
        return false
    }

    private static func isAlreadyClosedError(_ error: Error) -> Bool {
        if case DomainError.serverRefused(let code, _) = error {
            let lowered = code.lowercased()
            return lowered == LiveSurfaceContract.errorNotFound
                || lowered == LiveSurfaceContract.errorClosed
                || lowered == "surface_closed"
                || lowered == "surface_deleted"
                || lowered == "http_404"
                || lowered == "404"
        }
        return false
    }

    private static func koreanMessage(_ raw: String?, fallback: String) -> String {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return fallback
        }
        let hasHangul = trimmed.unicodeScalars.contains { scalar in
            (0xAC00...0xD7AF).contains(scalar.value)
        }
        return hasHangul ? trimmed : fallback
    }

    private static func localizedEndedMessage(_ raw: String?) -> String {
        koreanMessage(raw, fallback: "실행 화면이 종료되었어요.")
    }

    private static func currentISOTimestamp() -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.string(from: Date())
    }

    public func close() {
        contextGeneration &+= 1
        loadGeneration &+= 1
        presentation = .hidden
        returnsToDevices = false
        reopenChoice = nil
        openingChoice = nil
        isShowingTextInput = false
        textInputDraft = ""
        pausedForBackground = false
        disconnect()
        surfaces = []
        activeSurfaceId = nil
        clearFrameAndPendingState()
        latestGeometry = nil
        deviceList = .loading
        isAuthRevoked = false
        statusToast = nil
        errorMessage = nil
        activeContextKey = nil
        activeSessionId = nil
        rotatedSurfaceIds.removeAll()
        stoppingSurfaceId = nil
        pendingPowerOffSurface = nil
        poweringOffSurfaceId = nil
        activeClient = nil
    }

    private func leaveMirror() {
        guard presentation == .mirror else { return }
        presentation = returnsToDevices ? .devices : .hidden
        isShowingTextInput = false
    }

    public func load(
        sessionId: String,
        contextKey: String = "",
        scope: MobileScope?,
        capabilities cachedCapabilities: LiveSurfaceCapabilities? = nil,
        client: (any LiveSurfaceClientProtocol)?
    ) async {
        let nextContextKey = "\(contextKey)|\(sessionId)|\(scope?.rawValue ?? "none")"
        if activeContextKey != nextContextKey || client == nil {
            close()
        }
        loadGeneration &+= 1
        let gen = loadGeneration
        sessionScope = scope
        if isReadonly {
            clearLocalControlLease()
            isShowingTextInput = false
        }
        guard let client else {
            capabilities = LiveSurfaceCapabilities()
            return
        }
        activeClient = client
        activeContextKey = nextContextKey
        activeSessionId = sessionId
        do {
            let caps: LiveSurfaceCapabilities
            if let cachedCapabilities {
                caps = cachedCapabilities
            } else {
                caps = try await client.fetchCapabilities()
            }
            guard loadGeneration == gen, activeSessionId == sessionId else { return }
            capabilities = caps
            guard caps.surface else {
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                leaveMirror()
                return
            }
            let list = try await client.listSurfaces(sessionId: sessionId)
            guard loadGeneration == gen, activeSessionId == sessionId else { return }
            isAuthRevoked = false
            errorMessage = nil
            applyRefreshedList(list.surfaces)
        } catch {
            guard loadGeneration == gen, activeSessionId == sessionId else { return }
            if Self.isAuthRevokedError(error) {
                isAuthRevoked = true
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "이 실행 화면을 볼 권한이 없어요."
                leaveMirror()
            } else if Self.isTerminalTicketError(error) {
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "실행 화면 정보를 찾지 못했어요."
                leaveMirror()
            } else {
                errorMessage = "실행 화면 목록을 불러오지 못했어요."
            }
        }
    }

    public func refreshSurfaces(client: (any LiveSurfaceClientProtocol)?) async {
        guard let sessionId = activeSessionId, let client, capabilities.surface else { return }
        let expectedGen = loadGeneration
        do {
            let list = try await client.listSurfaces(sessionId: sessionId)
            guard loadGeneration == expectedGen, activeSessionId == sessionId else { return }
            isAuthRevoked = false
            if errorMessage == "실행 화면 목록을 불러오지 못했어요." {
                errorMessage = nil
            }
            applyRefreshedList(list.surfaces)
        } catch {
            guard loadGeneration == expectedGen, activeSessionId == sessionId else { return }
            if Self.isAuthRevokedError(error) {
                isAuthRevoked = true
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "이 실행 화면을 볼 권한이 없어요."
                leaveMirror()
            } else if Self.isTerminalTicketError(error) {
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "실행 화면이 닫혔어요."
                leaveMirror()
            }
        }
    }

    private func applyRefreshedList(_ incoming: [LiveSurfaceSummary]) {
        let previousActiveId = activeSurfaceId
        let streaming = hasLiveFeed ? activeSurface : nil
        var nextSurfaces = incoming.map { $0.surfaceId == streaming?.surfaceId ? streaming ?? $0 : $0 }
        let inFlightRemovalId = (poweringOffSurfaceId == previousActiveId || stoppingSurfaceId == previousActiveId)
            ? previousActiveId
            : nil
        if let inFlightRemovalId,
           !nextSurfaces.contains(where: { $0.surfaceId == inFlightRemovalId }),
           let existing = surfaces.first(where: { $0.surfaceId == inFlightRemovalId }) {
            nextSurfaces.append(existing)
        }
        surfaces = nextSurfaces
        let keepsActive = nextSurfaces.contains { $0.surfaceId == previousActiveId }
        if let pendingId = pendingPowerOffSurface?.surfaceId,
           !incoming.contains(where: { $0.surfaceId == pendingId && !$0.state.isTerminal }) {
            pendingPowerOffSurface = nil
        }
        if !keepsActive {
            activeSurfaceId = incoming.first?.surfaceId
            if previousActiveId != activeSurfaceId {
                clearFrameAndPendingState()
            }
        }
        if let current = activeSurface {
            latestGeometry = current.geometry ?? latestGeometry
            if current.state == .paused {
                latestFrameData = nil
            }
        } else {
            latestGeometry = nil
        }
        guard isShowingOverlay, !keepsActive else { return }
        disconnect()
        guard openingChoice == nil else { return }
        if errorMessage == nil {
            errorMessage = "실행 화면이 종료되었어요."
        }
        leaveMirror()
    }

    public func openOverlay(client: (any LiveSurfaceClientProtocol)?) {
        guard canDisplayChip else { return }
        presentation = .mirror
        returnsToDevices = false
        statusToast = nil
        errorMessage = nil
        if let current = activeSurface, let client {
            connect(surface: current, client: client)
        }
        if let client {
            Task { [weak self] in
                guard await self?.refreshCapabilities(client: client) == true else { return }
                await self?.refreshSurfaces(client: client)
                await self?.refreshDevices(client: client)
            }
        }
    }

    private func refreshCapabilities(client: (any LiveSurfaceClientProtocol)?) async -> Bool {
        guard let client else { return true }
        let generation = contextGeneration
        let latest = try? await client.fetchCapabilities()
        guard contextGeneration == generation else { return false }
        guard let latest else { return true }
        capabilities = latest
        if !latest.surface {
            disconnect()
            surfaces = []
            activeSurfaceId = nil
            clearFrameAndPendingState()
            if isShowingOverlay {
                errorMessage = LiveSurfaceOpenCopy.unavailable(
                    kind: .unknown,
                    reason: latest.unavailableReasons[LiveSurfaceContract.capLiveSurface]
                )
                leaveMirror()
            }
        }
        return true
    }

    public func openDevices(client: (any LiveSurfaceClientProtocol)?) async {
        guard canOpenDevices else { return }
        presentation = .devices
        returnsToDevices = true
        statusToast = nil
        errorMessage = nil
        guard await refreshCapabilities(client: client) else { return }
        await refreshSurfaces(client: client)
        await refreshDevices(client: client)
    }

    public func refreshDevices(client: (any LiveSurfaceClientProtocol)?) async {
        guard let client, capabilities.android || capabilities.ios else { return }
        let generation = contextGeneration
        let next: LiveSurfaceDeviceList
        do {
            next = .loaded(try await client.listDevices())
        } catch {
            next = .failed
        }
        guard contextGeneration == generation else { return }
        deviceList = next
    }

    public func open(_ choice: LiveSurfaceChoice, client: (any LiveSurfaceClientProtocol)?) async {
        await open(choice, client: client, canReopen: true)
    }

    private func open(
        _ choice: LiveSurfaceChoice,
        client: (any LiveSurfaceClientProtocol)?,
        canReopen: Bool
    ) async {
        guard let client, let sessionId = activeSessionId, openingChoice == nil else { return }
        if let reason = choice.unavailableReason {
            notify(reason)
            return
        }
        guard !(isShowingOverlay && isActive(choice) && socketTask != nil) else { return }
        openingChoice = choice
        statusToast = nil
        errorMessage = nil
        let generation = contextGeneration
        do {
            let list = try await client.listSurfaces(sessionId: sessionId)
            guard contextGeneration == generation else { return }
            applyRefreshedList(list.surfaces)
            if choice.requiresBoot {
                await refreshDevices(client: client)
                guard contextGeneration == generation else { return }
            }
            var resolvedTargetId = choice.targetId
            if choice.kind == .android,
               let avdName = LiveSurfaceDevice.androidAvdName(choice.targetId),
               let running = deviceList.runningDevice(forAvdName: avdName) {
                resolvedTargetId = running.deviceId
            }
            if let existing = surfaces.first(where: { candidate in
                if choice.matches(candidate, in: deviceList) {
                    return true
                }
                guard let resolvedTargetId,
                      candidate.kind == choice.kind,
                      !candidate.state.isTerminal,
                      choice.kind != .chrome else {
                    return false
                }
                return candidate.displayName.caseInsensitiveCompare(resolvedTargetId) == .orderedSame
            }) {
                openingChoice = nil
                let isBootingAvd = existing.state == .starting
                    && existing.kind == .android
                    && LiveSurfaceDevice.isAndroidAvdId(existing.displayName)
                show(existing, reopening: canReopen && !isReadonly && !isBootingAvd ? choice : nil, client: client)
                return
            }
            guard !isReadonly else {
                failOpening(LiveSurfaceOpenCopy.readonlyClosed)
                return
            }
            if choice.kind == .android,
               LiveSurfaceDevice.isAndroidAvdId(resolvedTargetId),
               let device = deviceList.devices.first(where: {
                   $0.platform == .android && $0.deviceId == resolvedTargetId
               }),
               device.canBoot == false {
                failOpening(LiveSurfaceOpenCopy.bootBlockedReason(device.bootBlockedReason))
                return
            }
            guard LiveSurfaceDevice.isVirtual(kind: choice.kind, deviceId: resolvedTargetId) else {
                failOpening(LiveSurfaceOpenCopy.noRunningDevice(choice.kind))
                return
            }
            if choice.kind == .ios {
                if !LiveSurfaceDevice.isValidIosSimulatorUdid(resolvedTargetId) {
                    if case .loaded = deviceList {
                    } else {
                        await refreshDevices(client: client)
                        guard contextGeneration == generation else { return }
                    }
                    resolvedTargetId = deviceList.uniqueBootedIosSimulatorUdid()
                }
                guard let iosUdid = resolvedTargetId,
                      LiveSurfaceDevice.isValidIosSimulatorUdid(iosUdid) else {
                    failOpening(LiveSurfaceOpenCopy.explicitIosRequired)
                    return
                }
                if case .loaded = deviceList, !deviceList.hasBootedIosSimulator(udid: iosUdid) {
                    failOpening(LiveSurfaceOpenCopy.noRunningDevice(.ios))
                    return
                }
                resolvedTargetId = iosUdid
            }
            let created = try await client.createSurface(
                sessionId: sessionId,
                request: LiveSurfaceCreateRequest(kind: choice.kind, targetId: resolvedTargetId)
            )
            guard contextGeneration == generation else {
                if !(isShowingOverlay && activeSurfaceId == created.surfaceId) {
                    try? await client.deleteSurface(surfaceId: created.surfaceId)
                    if activeSessionId == sessionId {
                        await refreshSurfaces(client: client)
                    }
                }
                return
            }
            loadGeneration &+= 1
            openingChoice = nil
            surfaces.removeAll { $0.surfaceId == created.surfaceId }
            surfaces.append(created)
            show(created, reopening: nil, client: client)
        } catch {
            guard contextGeneration == generation else { return }
            if case DomainError.serverRefused(let code, _) = error,
               code == LiveSurfaceContract.errorCapabilityUnavailable,
               let latest = try? await client.fetchCapabilities() {
                guard contextGeneration == generation else { return }
                capabilities = latest
            }
            if case DomainError.unauthorized = error {
                isAuthRevoked = true
            }
            if !isReadonly && Self.isPowerOffPolicyDeniedError(error) {
                if case DomainError.serverRefused(_, let serverMessage) = error {
                    if serverMessage.localizedCaseInsensitiveContains("explicit booted iOS simulator UDID") {
                        failOpening(LiveSurfaceOpenCopy.explicitIosRequired)
                        return
                    }
                    if serverMessage.localizedCaseInsensitiveContains("project-scoped mobile sessions cannot boot") {
                        failOpening(LiveSurfaceOpenCopy.scopedBootForbidden)
                        return
                    }
                }
                if choice.requiresBoot || LiveSurfaceDevice.isAndroidAvdId(choice.targetId) {
                    failOpening(LiveSurfaceOpenCopy.scopedBootForbidden)
                    return
                }
                if choice.kind == .ios && choice.targetId == nil {
                    failOpening(LiveSurfaceOpenCopy.explicitIosRequired)
                    return
                }
            }
            failOpening(LiveSurfaceOpenCopy.failure(kind: choice.kind, error: error, capabilities: capabilities))
        }
    }

    private func failOpening(_ message: String) {
        openingChoice = nil
        if isShowingOverlay, activeSurface == nil || socketTask == nil {
            disconnect()
            leaveMirror()
        }
        notify(message)
    }

    private func show(
        _ surface: LiveSurfaceSummary,
        reopening choice: LiveSurfaceChoice?,
        client: any LiveSurfaceClientProtocol
    ) {
        presentation = .mirror
        statusToast = nil
        errorMessage = nil
        selectSurface(surface, client: client)
        reopenChoice = choice
    }

    private func notify(_ message: String) {
        if isShowingOverlay {
            statusToast = message
        } else {
            errorMessage = message
        }
    }

    public func closeOverlay(client: (any LiveSurfaceClientProtocol)? = nil) {
        contextGeneration &+= 1
        openingChoice = nil
        stoppingSurfaceId = nil
        pendingPowerOffSurface = nil
        leaveMirror()
        pausedForBackground = false
        statusToast = nil
        let releaseTask = disconnectAndRelease()
        latestFrameData = nil
        refreshAfterClose(client: client, waitingFor: releaseTask)
    }

    public func dismiss(client: (any LiveSurfaceClientProtocol)? = nil) {
        guard isPresented else { return }
        returnsToDevices = false
        closeOverlay(client: client)
        presentation = .hidden
        errorMessage = nil
    }

    private func refreshAfterClose(
        client: (any LiveSurfaceClientProtocol)?,
        waitingFor releaseTask: Task<Void, Never>? = nil
    ) {
        guard let client else { return }
        let generation = contextGeneration
        Task { [weak self] in
            await releaseTask?.value
            await self?.refreshSurfaces(client: client)
            if self?.presentation == .devices {
                await self?.refreshDevices(client: client)
            }
            await self?.reconnectSleep(Self.idleSurfaceRemovalSeconds)
            guard let self, self.contextGeneration == generation, !self.isShowingOverlay else { return }
            await self.refreshSurfaces(client: client)
        }
    }

    public func selectSurface(_ surface: LiveSurfaceSummary, client: (any LiveSurfaceClientProtocol)?) {
        if activeSurfaceId != surface.surfaceId {
            switchToSurface(surface, resetRotation: true)
            if stoppingSurfaceId != surface.surfaceId {
                stoppingSurfaceId = nil
            }
        }
        if isShowingOverlay, let client {
            connect(surface: surface, client: client)
        }
    }

    public func handleScenePhase(_ phase: ScenePhase, client: (any LiveSurfaceClientProtocol)?) {
        switch phase {
        case .background:
            guard isPresented, !pausedForBackground else { return }
            pausedForBackground = true
            needsResumeOnLive = true
            latestFrameData = nil
            if let pause = LiveSurfaceClientMessageEncoder.pause(reason: .backgrounded) {
                sendTextFrame(pause)
            }
        case .inactive:
            break
        case .active:
            let wasPaused = pausedForBackground
            pausedForBackground = false
            if wasPaused, let resume = LiveSurfaceClientMessageEncoder.resume() {
                sendTextFrame(resume)
            }
            Task { [weak self] in
                guard let self else { return }
                await self.refreshSurfaces(client: client)
                if self.presentation == .devices {
                    await self.refreshDevices(client: client)
                }
                guard self.isShowingOverlay, !self.pausedForBackground, self.socketTask == nil,
                      let current = self.activeSurface, let client else { return }
                self.connect(surface: current, client: client)
            }
        @unknown default:
            break
        }
    }

    public func disconnect() {
        _ = disconnectAndRelease()
    }

    @discardableResult
    private func disconnectAndRelease() -> Task<Void, Never>? {
        let releaseText: String? = holdsLocalControlLease
            ? (localControlEpoch ?? activeSurface?.controlEpoch)
                .flatMap(LiveSurfaceClientMessageEncoder.controlRelease(controlEpoch:))
            : nil
        let socketToClose = webSocketTask
        socketGeneration &+= 1
        socketTask?.cancel()
        socketTask = nil
        webSocketTask = nil
        isConnecting = false
        hasLiveFeed = false
        needsResumeOnLive = false
        reopenChoice = nil
        clearLocalControlLease()
        pendingTextInputId = nil
        guard let socketToClose else { return nil }
        if let releaseText {
            let grace = Self.controlReleaseGraceNanoseconds
            return Task {
                await withTaskGroup(of: Void.self) { group in
                    group.addTask {
                        try? await socketToClose.send(.string(releaseText))
                    }
                    group.addTask {
                        try? await Task.sleep(nanoseconds: grace)
                    }
                    await group.next()
                    group.cancelAll()
                }
                socketToClose.cancel(with: .normalClosure, reason: nil)
            }
        } else {
            socketToClose.cancel(with: .normalClosure, reason: nil)
            return nil
        }
    }

    private func handleTerminalDisconnect(
        surfaceId: String,
        authRevoked: Bool,
        message: String,
        client: any LiveSurfaceClientProtocol
    ) async {
        webSocketTask?.cancel(with: .goingAway, reason: nil)
        webSocketTask = nil
        socketTask = nil
        isConnecting = false
        hasLiveFeed = false
        needsResumeOnLive = false
        clearFrameAndPendingState()
        surfaces.removeAll { $0.surfaceId == surfaceId }
        if activeSurfaceId == surfaceId {
            activeSurfaceId = surfaces.first?.surfaceId
        }
        if authRevoked {
            isAuthRevoked = true
            surfaces = []
            activeSurfaceId = nil
            pendingPowerOffSurface = nil
        } else if pendingPowerOffSurface?.surfaceId == surfaceId {
            pendingPowerOffSurface = nil
        }
        errorMessage = message
        leaveMirror()
        await refreshSurfaces(client: client)
    }

    private func isCurrentSocket(_ generation: UInt64) -> Bool {
        guard !Task.isCancelled else { return false }
        return socketGeneration == generation
    }

    public func connect(surface: LiveSurfaceSummary, client: any LiveSurfaceClientProtocol) {
        activeClient = client
        disconnect()
        let surfaceId = surface.surfaceId
        isConnecting = true
        errorMessage = nil
        frameAckState = LiveSurfaceFrameAckState()
        droppedSinceLastAck = 0
        let generation = socketGeneration

        socketTask = Task { [weak self] in
            guard let self else { return }
            var delaySeconds = 0.5
            while self.isCurrentSocket(generation) {
                do {
                    let ticket = try await client.issueTicket(surfaceId: surfaceId)
                    guard self.isCurrentSocket(generation) else { return }
                    let resolvedURL = await client.webSocketURL(surfaceId: surfaceId, ticket: ticket.ticket)
                    guard self.isCurrentSocket(generation) else { return }
                    guard let url = resolvedURL else {
                        self.isConnecting = false
                        self.clearFrameAndPendingState()
                        self.errorMessage = "실행 화면 연결 주소를 확인할 수 없어요."
                        self.updateSurfaceState(surfaceId: surfaceId, state: .error)
                        return
                    }
                    let ws = client.makeWebSocket(url: url)
                    self.webSocketTask = ws
                    ws.resume()
                    self.isConnecting = false
                    if let hello = LiveSurfaceClientMessageEncoder.hello(surfaceId: surfaceId) {
                        try await ws.send(.string(hello))
                    }
                    if let watch = LiveSurfaceClientMessageEncoder.watch(surfaceId: surfaceId) {
                        try await ws.send(.string(watch))
                    }
                    guard self.isCurrentSocket(generation) else { return }
                    if self.pausedForBackground {
                        self.needsResumeOnLive = true
                        if let pause = LiveSurfaceClientMessageEncoder.pause(reason: .backgrounded) {
                            try await ws.send(.string(pause))
                        }
                        guard self.isCurrentSocket(generation) else { return }
                        if !self.pausedForBackground, let resume = LiveSurfaceClientMessageEncoder.resume() {
                            try await ws.send(.string(resume))
                        }
                    }
                    while self.isCurrentSocket(generation) {
                        let msg = try await ws.receive()
                        guard self.isCurrentSocket(generation) else { return }
                        switch msg {
                        case .data(let data):
                            self.handleBinaryFrame(data)
                        case .string(let text):
                            let event = LiveSurfaceEventDecoder.decode(from: Data(text.utf8))
                            if case .ready = event {
                                self.reopenChoice = nil
                                delaySeconds = 0.5
                            }
                            self.handleServerEvent(event)
                            if case .ended(let endedId, _, let reasonCode, let endMessage) = event, endedId == surfaceId {
                                let fallbackCode = reasonCode ?? self.surfaces.first { $0.surfaceId == endedId }?.reasonCode
                                let priorError = self.activeSurfaceId == endedId ? self.errorMessage : nil
                                let resolved = LiveSurfaceOpenCopy.reasonMessage(code: fallbackCode)
                                    ?? priorError
                                    ?? Self.localizedEndedMessage(endMessage)
                                await self.handleTerminalDisconnect(
                                    surfaceId: surfaceId,
                                    authRevoked: false,
                                    message: resolved,
                                    client: client
                                )
                                return
                            }
                            if case .error(let code, let errMessage, _, _, _) = event,
                               Self.authRevokedErrorCodes.contains(code.lowercased()) {
                                await self.handleTerminalDisconnect(
                                    surfaceId: surfaceId,
                                    authRevoked: true,
                                    message: Self.koreanMessage(errMessage, fallback: "이 실행 화면을 볼 권한이 없어요."),
                                    client: client
                                )
                                return
                            }
                            if case .error(LiveSurfaceContract.errorViewerLimit, _, _, _, _) = event {
                                await self.handleTerminalDisconnect(
                                    surfaceId: surfaceId,
                                    authRevoked: false,
                                    message: LiveSurfaceOpenCopy.replaced,
                                    client: client
                                )
                                return
                            }
                        @unknown default:
                            break
                        }
                    }
                    return
                } catch {
                    guard self.isCurrentSocket(generation) else { return }
                    if Self.isTerminalTicketError(error) {
                        let revoked = Self.isAuthRevokedError(error)
                        if !revoked, let choice = self.reopenChoice {
                            self.reopenChoice = nil
                            self.surfaces.removeAll { $0.surfaceId == surfaceId }
                            self.isConnecting = false
                            self.socketTask = nil
                            await self.open(choice, client: client, canReopen: false)
                            return
                        }
                        let currentSurface = self.surfaces.first { $0.surfaceId == surfaceId }
                        let message: String
                        if revoked {
                            message = "이 실행 화면을 볼 권한이 없어요."
                        } else if let mapped = LiveSurfaceOpenCopy.reasonMessage(code: currentSurface?.reasonCode) {
                            message = mapped
                        } else if self.activeSurfaceId == surfaceId, let priorError = self.errorMessage, !priorError.isEmpty {
                            message = priorError
                        } else if currentSurface?.state == .starting && currentSurface?.kind == .android && LiveSurfaceDevice.isAndroidAvdId(currentSurface?.displayName) && Self.isAlreadyClosedError(error) {
                            message = LiveSurfaceOpenCopy.bootFailed
                        } else {
                            message = "실행 화면이 종료되었어요."
                        }
                        await self.handleTerminalDisconnect(
                            surfaceId: surfaceId,
                            authRevoked: revoked,
                            message: message,
                            client: client
                        )
                        return
                    }
                    self.webSocketTask?.cancel(with: .goingAway, reason: nil)
                    self.webSocketTask = nil
                    self.isConnecting = false
                    self.hasLiveFeed = false
                    self.clearFrameAndPendingState()
                    if self.activeSurface?.surfaceId == surfaceId && self.activeSurface?.state == .ended {
                        return
                    }
                    self.updateSurfaceState(surfaceId: surfaceId, state: .reconnecting)
                }
                await self.reconnectSleep(delaySeconds)
                delaySeconds = min(15.0, delaySeconds * 2.0)
            }
        }
    }

    public func handleBinaryFrame(_ data: Data) {
        if activeSurface?.state == .paused || pausedForBackground || isAuthRevoked {
            latestFrameData = nil
            return
        }
        if activeSurface?.state == .reconnecting {
            latestFrameData = nil
            if case .success(let frame) = LiveSurfaceFrameDecoder.decodeFrame(from: data) {
                sendFrameAck(generation: frame.header.generation, seq: frame.header.frameSeq)
            }
            return
        }
        guard case .success(let frame) = LiveSurfaceFrameDecoder.decodeFrame(from: data) else {
            return
        }
        let prevDropped = frameAckState.droppedTotal
        let shouldRender = frameAckState.receiveFrame(
            generation: frame.header.generation,
            seq: frame.header.frameSeq
        )
        droppedSinceLastAck += (frameAckState.droppedTotal - prevDropped)
        guard shouldRender else { return }
        latestFrameData = frame.payload
        latestGeometry = LiveSurfaceGeometry(
            width: Int(frame.header.width),
            height: Int(frame.header.height),
            rotationDeg: Int(frame.header.rotationDeg)
        )
        if let activeId = activeSurface?.surfaceId,
           let index = surfaces.firstIndex(where: { $0.surfaceId == activeId }) {
            let current = surfaces[index]
            surfaces[index] = LiveSurfaceSummary(
                surfaceId: current.surfaceId,
                sessionId: current.sessionId,
                kind: current.kind,
                state: current.state,
                displayName: current.displayName,
                subtitle: current.subtitle,
                actions: current.actions,
                controlEpoch: current.controlEpoch,
                controlOwner: current.controlOwner,
                controlOwnerLabel: current.controlOwnerLabel,
                canControl: current.canControl,
                geometry: latestGeometry,
                lastFrameAt: Self.currentISOTimestamp(),
                activeViewers: current.activeViewers,
                generation: current.generation,
                reasonCode: current.reasonCode,
                message: current.message
            )
        }
        sendFrameAck(generation: frame.header.generation, seq: frame.header.frameSeq)
    }

    private func sendFrameAck(generation: UInt64, seq: UInt64) {
        let dropped = droppedSinceLastAck
        droppedSinceLastAck = 0
        if let ackText = LiveSurfaceClientMessageEncoder.frameAck(
            generation: generation,
            frameSeq: seq,
            droppedSinceLast: dropped
        ) {
            sendTextFrame(ackText)
        }
        if let flushedSeq = frameAckState.receiveAck(generation: generation, seq: seq),
           let flushedText = LiveSurfaceClientMessageEncoder.frameAck(
                generation: generation,
                frameSeq: flushedSeq,
                droppedSinceLast: 0
           ) {
            sendTextFrame(flushedText)
        }
    }

    public func handleServerEvent(_ event: LiveSurfaceServerEvent) {
        switch event {
        case .ready(let surfaceId, let kind, let state, let generation, let epoch, let owner, let canControl, let actions, let geometry):
            clearLocalControlLease()
            hasLiveFeed = surfaceId == activeSurface?.surfaceId
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            let nextState = state == .unknown ? current.state : state
            if nextState == .paused {
                latestFrameData = nil
                needsResumeOnLive = true
            }
            surfaces[index] = LiveSurfaceSummary(
                surfaceId: current.surfaceId,
                sessionId: current.sessionId,
                kind: kind == .unknown ? current.kind : kind,
                state: nextState,
                displayName: current.displayName,
                subtitle: current.subtitle,
                actions: actions,
                controlEpoch: epoch,
                controlOwner: owner,
                controlOwnerLabel: current.controlOwnerLabel,
                canControl: canControl,
                geometry: geometry ?? current.geometry,
                lastFrameAt: current.lastFrameAt,
                activeViewers: current.activeViewers,
                generation: generation,
                reasonCode: nextState == .paused ? current.reasonCode : nil,
                message: nextState == .paused ? current.message : nil
            )
            if let geometry { latestGeometry = geometry }
            if nextState == .live,
               current.kind == .android,
               LiveSurfaceDevice.isAndroidAvdId(current.displayName),
               let client = activeClient {
                Task { [weak self] in
                    await self?.refreshDevices(client: client)
                }
            }
        case .state(let surfaceId, let state, let generation, let lastFrameAt, let pauseReason, let reasonCode, let message):
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            let wasStarting = current.state == .starting
            let resolvedReason = reasonCode ?? (pauseReason == .sensitiveScreen ? LiveSurfaceContract.errorSensitiveScreen : (pauseReason == .deviceLocked ? LiveSurfaceContract.errorDeviceLocked : nil))
            if state.isTerminal {
                clearFrameAndPendingState()
                if pendingPowerOffSurface?.surfaceId == surfaceId {
                    pendingPowerOffSurface = nil
                }
                if state == .error && surfaceId == activeSurfaceId {
                    errorMessage = LiveSurfaceOpenCopy.reasonMessage(code: resolvedReason)
                        ?? Self.koreanMessage(message, fallback: "연결이 끊겼어요.")
                }
            } else if state == .reconnecting {
                if surfaceId == activeSurfaceId {
                    latestFrameData = nil
                    pendingTextInputId = nil
                    releasingTextInputId = nil
                    clearPendingControlClaim()
                    isShowingTextInput = false
                    textInputDraft = ""
                }
            } else if state == .paused {
                holdForPause()
            }
            surfaces[index] = LiveSurfaceSummary(
                surfaceId: current.surfaceId,
                sessionId: current.sessionId,
                kind: current.kind,
                state: state,
                displayName: current.displayName,
                subtitle: current.subtitle,
                actions: current.actions,
                controlEpoch: current.controlEpoch,
                controlOwner: current.controlOwner,
                controlOwnerLabel: current.controlOwnerLabel,
                canControl: current.canControl,
                geometry: current.geometry,
                lastFrameAt: lastFrameAt ?? current.lastFrameAt,
                activeViewers: current.activeViewers,
                generation: generation,
                reasonCode: resolvedReason,
                message: message
            )
            if state == .live, surfaceId == activeSurface?.surfaceId {
                resumeIfNeeded()
                if wasStarting,
                   current.kind == .android,
                   LiveSurfaceDevice.isAndroidAvdId(current.displayName),
                   let client = activeClient {
                    Task { [weak self] in
                        await self?.refreshDevices(client: client)
                    }
                }
            }
        case .controlChanged(let surfaceId, let epoch, let owner, let label, let canControl, let previousEpoch):
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            var grantedAction: PendingControlAction?
            let preservePending = surfaceId == activeSurfaceId
                && pendingTextInputId != nil
                && pendingTextInputId == releasingTextInputId
            if !canControl || owner != .user {
                if preservePending {
                    releasingTextInputId = nil
                }
                clearLocalControlLease(preservePendingTextInput: preservePending)
            } else if surfaceId == activeSurfaceId {
                let claimMatched = pendingControlClaimId != nil
                    && (previousEpoch == nil || pendingControlClaimPrevEpoch == nil || previousEpoch == pendingControlClaimPrevEpoch)
                if claimMatched {
                    holdsLocalControlLease = true
                    localControlEpoch = epoch
                    grantedAction = pendingControlAction
                } else {
                    if preservePending {
                        releasingTextInputId = nil
                    }
                    clearLocalControlLease(preservePendingTextInput: preservePending)
                }
                pendingControlClaimId = nil
                pendingControlClaimPrevEpoch = nil
                pendingControlAction = nil
            }
            surfaces[index] = LiveSurfaceSummary(
                surfaceId: current.surfaceId,
                sessionId: current.sessionId,
                kind: current.kind,
                state: current.state,
                displayName: current.displayName,
                subtitle: current.subtitle,
                actions: current.actions,
                controlEpoch: epoch,
                controlOwner: owner,
                controlOwnerLabel: label,
                canControl: canControl,
                geometry: current.geometry,
                lastFrameAt: current.lastFrameAt,
                activeViewers: current.activeViewers,
                generation: current.generation,
                reasonCode: current.reasonCode,
                message: current.message
            )
            if let grantedAction {
                switch grantedAction {
                case .key(let key):
                    sendKey(key)
                case .openTextInput:
                    openTextInput()
                }
            }
        case .geometry(let surfaceId, _, let geometry):
            if surfaceId == activeSurface?.surfaceId {
                latestGeometry = geometry
            }
        case .inputAck(let inputId, _, let accepted):
            guard inputId == pendingTextInputId else { break }
            pendingTextInputId = nil
            releasingTextInputId = nil
            if accepted {
                textInputDraft = ""
                statusToast = "글자를 넣었어요"
            } else {
                statusToast = "글자를 넣지 못했어요"
            }
        case .error(let code, let message, _, _, let inputId):
            if let inputId, inputId == pendingTextInputId {
                pendingTextInputId = nil
                releasingTextInputId = nil
            }
            if code == LiveSurfaceContract.errorStaleControlEpoch || code == LiveSurfaceContract.errorControlNotHeld {
                clearLocalControlLease()
                statusToast = "다른 곳에서 제어권이 바뀌었어요. 다시 넘겨받아 주세요."
            } else if code == LiveSurfaceContract.errorSensitiveScreen {
                markForcedPause(code)
            } else if code == LiveSurfaceContract.errorDeviceLocked {
                markForcedPause(code)
            } else if code == LiveSurfaceContract.errorDeviceBooting {
                clearPendingControlClaim()
                statusToast = LiveSurfaceOpenCopy.deviceBooting
            } else if let mapped = LiveSurfaceOpenCopy.reasonMessage(code: code) {
                clearPendingControlClaim()
                statusToast = mapped
            } else if Self.authRevokedErrorCodes.contains(code.lowercased()) {
                clearFrameAndPendingState()
                isAuthRevoked = true
                errorMessage = Self.koreanMessage(message, fallback: "이 실행 화면을 볼 권한이 없어요.")
            } else {
                clearPendingControlClaim()
                statusToast = Self.koreanMessage(message, fallback: "요청을 처리하지 못했어요.")
            }
        case .ended(let surfaceId, _, let reasonCode, let message):
            let prevReason = surfaces.first { $0.surfaceId == surfaceId }?.reasonCode
            clearFrameAndPendingState()
            if pendingPowerOffSurface?.surfaceId == surfaceId {
                pendingPowerOffSurface = nil
            }
            updateSurfaceState(surfaceId: surfaceId, state: .ended, reasonCode: reasonCode ?? prevReason, message: message)
            if surfaceId == activeSurfaceId {
                if let mapped = LiveSurfaceOpenCopy.reasonMessage(code: reasonCode) ?? LiveSurfaceOpenCopy.reasonMessage(code: prevReason) {
                    errorMessage = mapped
                } else if errorMessage == nil {
                    errorMessage = Self.localizedEndedMessage(message)
                }
            }
        case .unknown:
            break
        }
    }

    private func holdForPause() {
        latestFrameData = nil
        pendingTextInputId = nil
        releasingTextInputId = nil
        clearPendingControlClaim()
        needsResumeOnLive = true
    }

    private func markForcedPause(_ code: String) {
        holdForPause()
        guard let surface = activeSurface else { return }
        updateSurfaceState(surfaceId: surface.surfaceId, state: .paused, reasonCode: code)
    }

    private func resumeIfNeeded() {
        guard needsResumeOnLive, isShowingOverlay, !pausedForBackground,
              let resume = LiveSurfaceClientMessageEncoder.resume() else { return }
        needsResumeOnLive = false
        sendTextFrame(resume)
    }

    public func toggleControl() {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = blockedControlMessage(surface)
            return
        }
        inputCounter &+= 1
        if isControllingLocally {
            let epoch = localControlEpoch ?? surface.controlEpoch
            let preservePending = pendingTextInputId != nil
            releasingTextInputId = pendingTextInputId
            clearLocalControlLease(preservePendingTextInput: preservePending)
            if let text = LiveSurfaceClientMessageEncoder.controlRelease(controlEpoch: epoch) {
                sendTextFrame(text)
            }
        } else {
            guard pendingControlClaimId == nil else { return }
            let reqId = "req-\(inputCounter)"
            pendingControlClaimId = reqId
            pendingControlClaimPrevEpoch = surface.controlEpoch
            if let text = LiveSurfaceClientMessageEncoder.controlClaim(
                requestId: reqId,
                expectedEpoch: surface.controlEpoch
            ) {
                sendTextFrame(text)
            }
        }
    }

    public func sendTap(x: Double, y: Double) {
        guard let surface = activeSurface else { return }
        let point = LiveSurfaceNormalizedPoint(x: x, y: y)
        guard isControllingLocally else {
            statusToast = canControlActiveSurface() ? "넘겨받기를 누르면 직접 다룰 수 있어요" : blockedControlMessage(surface)
            return
        }
        guard surface.actions.tap else { return }
        if let err = LiveSurfaceInputValidator.validateTap(
            point: point,
            controlEpoch: localControlEpoch ?? surface.controlEpoch,
            canControl: canControlActiveSurface()
        ) {
            statusToast = err == .readOnlyForbidden ? "이 기기에서는 보기만 할 수 있어요" : "입력을 보내지 못했어요"
            return
        }
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.tap(
            inputId: "inp-\(inputCounter)",
            controlEpoch: localControlEpoch ?? surface.controlEpoch,
            point: point
        ) {
            sendTextFrame(text)
        }
    }

    public func sendSwipe(startX: Double, startY: Double, endX: Double, endY: Double) {
        guard let surface = activeSurface, isControllingLocally, surface.actions.swipe else { return }
        let start = LiveSurfaceNormalizedPoint(x: startX, y: startY)
        let end = LiveSurfaceNormalizedPoint(x: endX, y: endY)
        let epoch = localControlEpoch ?? surface.controlEpoch
        guard LiveSurfaceInputValidator.validateSwipe(
            start: start,
            end: end,
            controlEpoch: epoch,
            canControl: canControlActiveSurface()
        ) == nil else {
            return
        }
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.swipe(
            inputId: "inp-\(inputCounter)",
            controlEpoch: epoch,
            start: start,
            end: end
        ) {
            sendTextFrame(text)
        }
    }

    public func openRecents() {
        guard let surface = activeSurface,
              surface.kind == .android || surface.kind == .ios else {
            return
        }
        guard canControlActiveSurface() else {
            statusToast = blockedControlMessage(surface)
            return
        }
        guard isControllingLocally else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return
        }
        guard surface.actions.swipe else {
            statusToast = "이 화면에서는 앱 전환을 지원하지 않아요"
            return
        }
        sendSwipe(startX: 0.5, startY: 0.97, endX: 0.5, endY: 0.55)
    }

    public func sendKey(_ key: LiveSurfaceKey) {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = blockedControlMessage(surface)
            return
        }
        if key == .home && !surface.actions.home { return }
        if key == .back && !(surface.kind.supportsBackButton && surface.actions.back) { return }
        if key == .enter && !surface.actions.enter { return }
        guard isControllingLocally else {
            pendingControlAction = .key(key)
            toggleControl()
            return
        }
        let epoch = localControlEpoch ?? surface.controlEpoch
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.key(
            inputId: "inp-\(inputCounter)",
            controlEpoch: epoch,
            key: key
        ) {
            sendTextFrame(text)
        }
    }

    public func openTextInput() {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = blockedControlMessage(surface)
            return
        }
        guard surface.actions.unicodeText else {
            statusToast = "이 화면에서는 글자 입력을 지원하지 않아요"
            return
        }
        guard isControllingLocally else {
            pendingControlAction = .openTextInput
            toggleControl()
            return
        }
        isShowingTextInput = true
    }

    public func closeTextInput() {
        if pendingControlAction == .openTextInput {
            pendingControlAction = nil
        }
        isShowingTextInput = false
    }

    @discardableResult
    public func submitTextInput(isComposing: Bool = false) async -> Bool {
        guard let surface = activeSurface else { return false }
        guard canControlActiveSurface() else {
            statusToast = blockedControlMessage(surface)
            return false
        }
        guard isControllingLocally else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return false
        }
        guard surface.actions.unicodeText else {
            statusToast = "이 화면에서는 글자 입력을 지원하지 않아요"
            return false
        }
        let trimmed = textInputDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            statusToast = "넣을 글을 먼저 적어 주세요"
            return false
        }
        let epoch = localControlEpoch ?? surface.controlEpoch
        if let err = LiveSurfaceInputValidator.validateText(
            trimmed,
            isComposing: isComposing,
            actionComposing: isComposing,
            controlEpoch: epoch,
            canControl: canControlActiveSurface()
        ) {
            switch err {
            case .composingRejected:
                statusToast = "글자를 완성한 뒤 보내 주세요"
            case .textTooLarge:
                statusToast = "글이 너무 길어요"
            default:
                statusToast = "이 기기에서는 보기만 할 수 있어요"
            }
            return false
        }
        guard let ws = webSocketTask else {
            statusToast = "연결 상태를 확인하고 다시 시도하세요"
            return false
        }
        inputCounter &+= 1
        let inputId = "inp-\(inputCounter)"
        guard let text = LiveSurfaceClientMessageEncoder.text(
            inputId: inputId,
            controlEpoch: epoch,
            value: trimmed
        ) else {
            return false
        }
        pendingTextInputId = inputId
        do {
            try await ws.send(.string(text))
            return true
        } catch {
            if pendingTextInputId == inputId {
                pendingTextInputId = nil
                releasingTextInputId = nil
            }
            statusToast = "글자를 넣지 못했어요"
            return false
        }
    }

    private func sendTextFrame(_ text: String) {
        guard let ws = webSocketTask else { return }
        Task {
            try? await ws.send(.string(text))
        }
    }

    private func updateSurfaceState(
        surfaceId: String,
        state: LiveSurfaceState,
        reasonCode: String? = nil,
        message: String? = nil
    ) {
        guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
        let current = surfaces[index]
        surfaces[index] = LiveSurfaceSummary(
            surfaceId: current.surfaceId,
            sessionId: current.sessionId,
            kind: current.kind,
            state: state,
            displayName: current.displayName,
            subtitle: current.subtitle,
            actions: current.actions,
            controlEpoch: current.controlEpoch,
            controlOwner: current.controlOwner,
            controlOwnerLabel: current.controlOwnerLabel,
            canControl: current.canControl,
            geometry: current.geometry,
            lastFrameAt: current.lastFrameAt,
            activeViewers: current.activeViewers,
            generation: current.generation,
            reasonCode: reasonCode ?? current.reasonCode,
            message: message ?? current.message
        )
    }
}

public struct LiveSurfaceMirrorChip: View {
    @Environment(\.colorScheme) private var colorScheme
    private let text: String
    private let iconName: String
    private let action: () -> Void

    public init(text: String, iconName: String = "iphone", action: @escaping () -> Void) {
        self.text = text
        self.iconName = iconName
        self.action = action
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: iconName)
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg)
                Text(text)
                    .font(AgentFlowFont.xxs.weight(.medium))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.controlMd)
            .background(palette.hov, in: Capsule())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityIdentifier("live-surface-open-chip")
    }
}

public struct LiveSurfaceMirrorView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Bindable private var viewModel: LiveSurfaceMirrorViewModel
    private let client: (any LiveSurfaceClientProtocol)?
    private let onCaptureScreenshot: ((Data) -> Void)?

    public init(
        viewModel: LiveSurfaceMirrorViewModel,
        client: (any LiveSurfaceClientProtocol)?,
        onCaptureScreenshot: ((Data) -> Void)? = nil
    ) {
        self.viewModel = viewModel
        self.client = client
        self.onCaptureScreenshot = onCaptureScreenshot
    }

    @State private var isViewportExpanded = false

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let surface = viewModel.activeSurface
        let isReadonly = viewModel.isInputLocked
        let isDisconnected = surface?.state.isTerminal == true
        let isReconnecting = surface?.state == .reconnecting || viewModel.isConnecting

        VStack(spacing: 0) {
            if let surface {
                if !isViewportExpanded {
                    minimalMirrorBar(
                        surface: surface,
                        isReadonly: isReadonly,
                        isDisconnected: isDisconnected || isReconnecting,
                        palette: palette
                    )

                    Divider().overlay(palette.line)
                }

                if let error = viewModel.errorMessage, !error.isEmpty {
                    NaraNote(message: error, tone: .failed)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-error-banner")
                }

                if let opening = viewModel.openingChoice {
                    NaraNote(message: "\(opening.name) 여는 중", tone: .neutral)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-opening-note")
                } else if let toast = viewModel.statusToast, !toast.isEmpty {
                    NaraNote(message: toast, tone: .neutral)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-toast")
                }

                if !isViewportExpanded {
                    Spacer(minLength: AgentFlowSpace.u2)
                }

                ZStack(alignment: .topTrailing) {
                    frameViewport(surface: surface, isDisconnected: isDisconnected, isReconnecting: isReconnecting, palette: palette)
                        .frame(
                            maxWidth: .infinity,
                            maxHeight: isViewportExpanded ? .infinity : nil
                        )
                        .padding(.horizontal, isViewportExpanded ? 0 : AgentFlowSpace.u4)

                    if isViewportExpanded {
                        Button {
                            viewModel.closeOverlay(client: client)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                                .foregroundStyle(palette.fg)
                                .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                                .background(palette.s2, in: Circle())
                                .overlay(Circle().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .padding(.top, AgentFlowSpace.u2)
                        .padding(.trailing, AgentFlowSpace.u3)
                        .accessibilityLabel("미러링 닫기")
                        .accessibilityIdentifier("live-surface-close")
                    }
                }
                .overlay(alignment: .bottom) {
                    if isViewportExpanded {
                        mirrorToolbar(
                            surface: surface,
                            isReadonly: isReadonly,
                            isDisconnected: isDisconnected || isReconnecting,
                            palette: palette
                        )
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u3)
                    }
                }

                if !isViewportExpanded {
                    Spacer(minLength: AgentFlowSpace.u2)
                }

                if viewModel.isShowingTextInput
                    && !isReadonly
                    && !isDisconnected
                    && !isReconnecting
                    && surface.state != .paused
                    && surface.actions.unicodeText {
                    textInputBar(surface: surface, palette: palette)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u2)
                }

                if isReadonly || isDisconnected || isReconnecting || surface.state == .paused || surface.isTerminalBootFailure {
                    controlFooter(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected, isReconnecting: isReconnecting)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u2)
                }

                if !isViewportExpanded {
                    mirrorToolbar(
                        surface: surface,
                        isReadonly: isReadonly,
                        isDisconnected: isDisconnected || isReconnecting,
                        palette: palette
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.bottom, AgentFlowSpace.u3)
                }
            } else {
                NaraHead(
                    title: "실행 화면",
                    leading: NaraHeadAction(
                        id: "live-surface-close",
                        systemImage: "xmark",
                        label: "닫기",
                        action: { viewModel.closeOverlay(client: client) }
                    )
                )
                Divider().overlay(palette.line)
                NaraNote(
                    message: viewModel.openingChoice.map { "\($0.name) 여는 중" } ?? "열린 화면이 없어요",
                    tone: .neutral
                )
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityIdentifier("live-surface-empty-note")
                Spacer(minLength: 0)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        .overlay {
            if let alert = viewModel.powerOffAlert {
                ZStack {
                    Color.black.opacity(AgentFlowOpacity.scrim)
                        .ignoresSafeArea()
                        .onTapGesture { viewModel.cancelPowerOff() }
                    NaraAlert(
                        model: alert,
                        onPrimary: {
                            Task { await viewModel.confirmPowerOff(client: client) }
                        },
                        onSecondary: {
                            viewModel.cancelPowerOff()
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u6)
                    .accessibilityIdentifier("live-surface-power-off-alert")
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("live-surface-mirror-overlay")
    }

    private func minimalMirrorBar(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let switches = switchActions()
        let statusTitle = headerStatusText(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected)
        let dotColor: Color = isDisconnected
            ? palette.failed
            : (surface.state == .paused
                ? palette.needs
                : (isReadonly ? palette.fg3 : (viewModel.isControllingLocally ? palette.done : palette.running)))
        return HStack(spacing: AgentFlowSpace.u2) {
            if !switches.isEmpty {
                Menu {
                    ForEach(switches) { choice in
                        Button(action: choice.action) {
                            Label(choice.label, systemImage: choice.systemImage)
                            if let detail = choice.detail {
                                Text(detail)
                            }
                        }
                        .disabled(!choice.isEnabled)
                        .accessibilityIdentifier(choice.id)
                    }
                } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        Image(systemName: surface.kind.systemIconName)
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                            .foregroundStyle(palette.fg2)
                        Text(verbatim: viewModel.displayName(of: surface))
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .lineLimit(1)
                            .truncationMode(.tail)
                        Image(systemName: "chevron.down")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .layoutPriority(1)
                .accessibilityLabel("기기 바꾸기, 지금 \(viewModel.displayName(of: surface))")
                .accessibilityIdentifier("live-surface-switcher")
            } else {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: surface.kind.systemIconName)
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                        .foregroundStyle(palette.fg2)
                    Text(verbatim: viewModel.displayName(of: surface))
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                .padding(.horizontal, AgentFlowSpace.u2)
                .frame(minHeight: AgentFlowComponentSize.composerButton)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("live-surface-device-name")
            }

            Spacer(minLength: AgentFlowSpace.u1)

            HStack(spacing: AgentFlowSpace.u1_5) {
                Circle()
                    .fill(dotColor)
                    .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                Text(statusTitle)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .lineLimit(1)
            }
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("live-surface-status")

            Button {
                viewModel.closeOverlay(client: client)
            } label: {
                Image(systemName: "xmark")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(palette.fg)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel("미러링 닫기")
            .accessibilityIdentifier("live-surface-close")
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .padding(.vertical, AgentFlowSpace.u1)
        .background(palette.bg)
    }

    private func headerStatusText(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool
    ) -> String {
        if surface.state.isTerminal { return "연결 끊김" }
        if isDisconnected { return "다시 연결 중" }
        if surface.isSensitivePaused { return "민감한 화면" }
        if surface.isDeviceLockedPaused { return "잠김" }
        if surface.state == .paused { return "일시정지" }
        if surface.state == .starting { return "여는 중" }
        if isReadonly { return "보기 전용" }
        if viewModel.isControllingLocally { return "내가 제어 중" }
        if surface.controlOwner == .user { return "다른 기기" }
        return "AI 제어 중"
    }

    private func mirrorToolbar(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let actions = headActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected)
        let menuItems = overflowActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected)
        let canUseTools = !isReadonly && !isDisconnected && surface.state != .paused && surface.state != .starting
        let showText = canUseTools && surface.actions.unicodeText
        let showCapture = !isReadonly && viewModel.canCaptureCurrentFrame && onCaptureScreenshot != nil
        let hasNavGroup = !actions.isEmpty
        let hasToolGroup = showText || showCapture
        return HStack(spacing: AgentFlowSpace.u1) {
            ForEach(actions) { item in
                Button(action: item.action) {
                    Image(systemName: item.systemImage)
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(palette.fg2)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .disabled(!item.isEnabled)
                .accessibilityLabel(item.label)
                .accessibilityIdentifier(item.id)
            }

            if hasNavGroup && hasToolGroup {
                Divider()
                    .frame(height: AgentFlowSpace.u5)
                    .overlay(palette.line)
                    .padding(.horizontal, AgentFlowSpace.u1)
            }

            if showText {
                Button {
                    viewModel.openTextInput()
                } label: {
                    Image(systemName: "keyboard")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(viewModel.isShowingTextInput ? palette.fg : palette.fg2)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .background(viewModel.isShowingTextInput ? palette.sel : Color.clear, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel("글 입력")
                .accessibilityIdentifier("live-surface-open-text")
            }

            if showCapture {
                Button {
                    if let data = viewModel.latestFrameData, let onCaptureScreenshot {
                        onCaptureScreenshot(data)
                    } else {
                        viewModel.setCaptureToast("저장할 화면이 아직 없어요")
                    }
                } label: {
                    Image(systemName: "camera")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                        .foregroundStyle(palette.fg2)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel("화면 캡처")
                .accessibilityIdentifier("live-surface-capture")
            }

            if hasNavGroup || hasToolGroup {
                Divider()
                    .frame(height: AgentFlowSpace.u5)
                    .overlay(palette.line)
                    .padding(.horizontal, AgentFlowSpace.u1)
            }

            Button {
                isViewportExpanded.toggle()
            } label: {
                Image(systemName: isViewportExpanded ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                    .foregroundStyle(isViewportExpanded ? palette.fg : palette.fg2)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
            }
            .buttonStyle(TactilePillButtonStyle())
            .accessibilityLabel(isViewportExpanded ? "화면 축소" : "화면 확대")
            .accessibilityIdentifier("live-surface-zoom-toggle")

            Menu {
                ForEach(menuItems) { item in
                    if item.choices.isEmpty {
                        Button(
                            role: (item.id == "live-surface-menu-stop" || item.id == "live-surface-menu-power-off") ? .destructive : nil,
                            action: item.action
                        ) {
                            Label(item.label, systemImage: item.systemImage)
                            if let detail = item.detail {
                                Text(detail)
                            }
                        }
                        .disabled(!item.isEnabled)
                        .accessibilityIdentifier(item.id)
                    } else {
                        Menu {
                            ForEach(item.choices) { choice in
                                Button(action: choice.action) {
                                    Label(choice.label, systemImage: choice.systemImage)
                                    if let detail = choice.detail {
                                        Text(detail)
                                    }
                                }
                                .disabled(!choice.isEnabled)
                                .accessibilityIdentifier(choice.id)
                            }
                        } label: {
                            Label(item.label, systemImage: item.systemImage)
                        }
                        .accessibilityIdentifier(item.id)
                    }
                }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                    .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .tint(palette.fg2)
            .accessibilityLabel("더보기")
            .accessibilityIdentifier("live-surface-menu")
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .padding(.vertical, AgentFlowSpace.u1)
        .background(
            Capsule(style: .continuous)
                .fill(palette.s2)
        )
        .overlay(
            Capsule(style: .continuous)
                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
        )
        .shadow(
            color: colorScheme == .dark ? .clear : AgentFlowElevation.lift2.shadowColor(isDark: false),
            radius: AgentFlowElevation.lift2.shadowRadius(isDark: false),
            x: 0,
            y: AgentFlowElevation.lift2.shadowY()
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("live-surface-toolbar")
    }

    func headActions(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool
    ) -> [NaraHeadAction] {
        guard !isReadonly && !isDisconnected && surface.state != .paused && surface.state != .starting else { return [] }
        var list: [NaraHeadAction] = []
        if surface.kind == .android && surface.kind.supportsBackButton && surface.actions.back {
            list.append(
                NaraHeadAction(
                    id: "live-surface-key-back",
                    systemImage: "arrow.left",
                    label: "뒤로",
                    action: { viewModel.sendKey(.back) }
                )
            )
        }
        if surface.kind == .chrome {
            list.append(
                NaraHeadAction(
                    id: "live-surface-key-refresh",
                    systemImage: "arrow.clockwise",
                    label: "새로고침",
                    isEnabled: client != nil,
                    action: { viewModel.reloadStream(client: client) }
                )
            )
        } else if surface.actions.home {
            list.append(
                NaraHeadAction(
                    id: "live-surface-key-home",
                    systemImage: "house",
                    label: "홈",
                    action: { viewModel.sendKey(.home) }
                )
            )
        }
        return list
    }

    func overflowActions(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool
    ) -> [NaraHeadAction] {
        let canOperate = !isReadonly && !isDisconnected && surface.state != .paused && surface.state != .starting
        var list: [NaraHeadAction] = []
        list.append(
            NaraHeadAction(
                id: "live-surface-menu-reload",
                systemImage: "arrow.clockwise",
                label: "스트림 새로고침",
                isEnabled: client != nil,
                action: { viewModel.reloadStream(client: client) }
            )
        )
        if canOperate && (surface.kind == .android || surface.kind == .ios) {
            list.append(
                NaraHeadAction(
                    id: "live-surface-menu-rotate",
                    systemImage: "rotate.right",
                    label: "화면 회전",
                    action: { viewModel.toggleRotation() }
                )
            )
        }
        if canOperate && surface.actions.swipe && (surface.kind == .android || surface.kind == .ios) {
            list.append(
                NaraHeadAction(
                    id: "live-surface-menu-recents",
                    systemImage: "square.stack",
                    label: "최근 앱",
                    action: { viewModel.openRecents() }
                )
            )
        }
        if canOperate {
            list.append(
                NaraHeadAction(
                    id: "live-surface-control-toggle",
                    systemImage: viewModel.isControllingLocally ? "hand.raised.slash" : "hand.tap",
                    label: viewModel.isControllingLocally ? "돌려주기" : (viewModel.isAwaitingControlClaim ? "넘겨받는 중" : "넘겨받기"),
                    isEnabled: viewModel.isControllingLocally || (!viewModel.isAwaitingControlClaim && viewModel.canControlActiveSurface()),
                    action: { viewModel.toggleControl() }
                )
            )
        }
        let switches = switchActions()
        if !switches.isEmpty {
            list.append(
                NaraHeadAction(
                    id: "live-surface-menu-switch",
                    systemImage: "rectangle.on.rectangle",
                    label: "기기 전환",
                    choices: switches
                )
            )
        }
        if !isReadonly {
            list.append(
                NaraHeadAction(
                    id: "live-surface-menu-stop",
                    systemImage: "stop.circle",
                    label: "미러링 종료",
                    isEnabled: client != nil && viewModel.stoppingSurfaceId == nil && viewModel.poweringOffSurfaceId == nil,
                    action: { Task { await viewModel.stopActiveSurface(client: client) } }
                )
            )
            if viewModel.canPowerOffActiveDevice(client: client) {
                list.append(
                    NaraHeadAction(
                        id: "live-surface-menu-power-off",
                        systemImage: "power",
                        label: "전원 종료",
                        isEnabled: client != nil && viewModel.poweringOffSurfaceId == nil,
                        action: { viewModel.requestPowerOffConfirmation(client: client) }
                    )
                )
            }
        }
        return list
    }

    private func switchActions() -> [NaraHeadAction] {
        let choices = viewModel.choices.filter { $0.unavailableReason == nil && (!viewModel.isReadonly || $0.isOpen) }
        guard choices.contains(where: { !viewModel.isActive($0) }) else { return [] }
        let ordered = choices.filter(\.isOpen) + choices.filter { !$0.isOpen }
        return ordered.map { choice in
            let isActive = viewModel.isActive(choice)
            let detail: String
            if let reason = choice.unavailableReason {
                detail = reason
            } else if choice.isOpen {
                detail = choice.kind.categoryKo
            } else if choice.requiresBoot {
                detail = "\(choice.kind.categoryKo) · 꺼짐 · 켜기"
            } else {
                detail = "\(choice.kind.categoryKo) · 열기"
            }
            return NaraHeadAction(
                id: "live-surface-switch-\(choice.id)",
                systemImage: isActive ? "checkmark" : choice.kind.systemIconName,
                label: choice.name,
                detail: detail,
                isEnabled: choice.unavailableReason == nil && viewModel.openingChoice == nil,
                action: { Task { await viewModel.open(choice, client: client) } }
            )
        }
    }

    @ViewBuilder
    private func frameViewport(
        surface: LiveSurfaceSummary,
        isDisconnected: Bool,
        isReconnecting: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let baseRatio = (viewModel.latestGeometry ?? surface.geometry)?.aspectRatio ?? (9.0 / 19.5)
        let isRotated = viewModel.isActiveSurfaceRotated
        let ratio = isRotated && baseRatio > 0 ? (1.0 / baseRatio) : baseRatio
        let cornerRadius: CGFloat = isViewportExpanded ? 0 : AgentFlowRadius.lg
        ZStack {
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .fill(palette.s1)
                .overlay(
                    RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: isViewportExpanded ? 0 : AgentFlowBorder.hairline)
                )

            if surface.state != .paused,
               surface.state != .reconnecting,
               !viewModel.isAuthRevoked,
               let data = viewModel.latestFrameData,
               let image = platformImage(from: data) {
                GeometryReader { proxy in
                    let size = proxy.size
                    image
                        .resizable()
                        .scaledToFit()
                        .frame(
                            width: isRotated ? size.height : size.width,
                            height: isRotated ? size.width : size.height
                        )
                        .rotationEffect(isRotated ? .degrees(90) : .zero)
                        .frame(width: size.width, height: size.height)
                        .opacity((isDisconnected || isReconnecting) ? AgentFlowOpacity.disabled : 1)
                        .contentShape(Rectangle())
                        .allowsHitTesting(!isDisconnected && !isReconnecting && !viewModel.isInputLocked)
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onEnded { value in
                                    guard size.width > 0, size.height > 0 else { return }
                                    let start = LiveSurfaceCoordinateMapper.map(
                                        point: value.startLocation,
                                        in: size,
                                        rotated: isRotated
                                    )
                                    let end = LiveSurfaceCoordinateMapper.map(
                                        point: value.location,
                                        in: size,
                                        rotated: isRotated
                                    )
                                    if hypot(end.x - start.x, end.y - start.y) < 0.03 {
                                        viewModel.sendTap(x: end.x, y: end.y)
                                    } else {
                                        viewModel.sendSwipe(
                                            startX: start.x,
                                            startY: start.y,
                                            endX: end.x,
                                            endY: end.y
                                        )
                                    }
                                }
                        )
                }
                .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
            }

            if surface.isSensitivePaused {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "lock.shield")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                        .foregroundStyle(palette.fg3)
                    Text("인증 화면 보호 중")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .accessibilityIdentifier("live-surface-sensitive-note")
            } else if surface.isDeviceLockedPaused {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "lock")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                        .foregroundStyle(palette.fg3)
                    Text("기기가 잠겨 있어요")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .accessibilityIdentifier("live-surface-locked-note")
            } else if surface.state == .paused && !isReconnecting {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: "pause.circle")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                        .foregroundStyle(palette.fg3)
                    Text("화면을 잠시 멈췄어요")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .accessibilityIdentifier("live-surface-paused-note")
            } else if viewModel.latestFrameData == nil && (isDisconnected || isReconnecting) {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: isDisconnected ? "wifi.slash" : "arrow.triangle.2.circlepath")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                        .foregroundStyle(palette.fg3)
                    Text(
                        isDisconnected
                            ? (surface.state == .error || surface.state == .ended
                                ? (surface.reasonCode == LiveSurfaceContract.errorBootTimeout
                                    ? "부팅 시간이 초과됐어요"
                                    : (surface.reasonCode == LiveSurfaceContract.errorBootFailed
                                        ? "에뮬레이터를 켜지 못했어요"
                                        : "연결이 끊겼어요"))
                                : "연결이 끊겼어요")
                            : "다시 연결하는 중"
                    )
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                }
            } else if viewModel.latestFrameData == nil {
                VStack(spacing: AgentFlowSpace.u2) {
                    ProgressView()
                    Text(surface.state == .starting && surface.kind == .android ? "기기를 켜는 중" : "화면을 불러오는 중")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .accessibilityIdentifier(surface.state == .starting ? "live-surface-booting-note" : "live-surface-loading-note")
            }
        }
        .aspectRatio(ratio, contentMode: .fit)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("live-surface-viewport")
    }

    private func textInputBar(surface: LiveSurfaceSummary, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            TextField("\(viewModel.displayName(of: surface))에 넣을 글", text: $viewModel.textInputDraft)
                .font(AgentFlowFont.ui)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .background(palette.s1, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .accessibilityIdentifier("live-surface-text-input")
            Button("넣기") {
                Task {
                    await viewModel.submitTextInput()
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(viewModel.isAwaitingTextAck)
            .accessibilityIdentifier("live-surface-text-submit")
            Button {
                viewModel.closeTextInput()
            } label: {
                Image(systemName: "chevron.down")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
            }
            .accessibilityLabel("글자 입력 닫기")
            .accessibilityIdentifier("live-surface-text-close")
        }
    }

    private func controlFooter(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool,
        isReconnecting: Bool
    ) -> some View {
        let title = LiveSurfaceMirrorCopy.controlStatusTitle(
            surface: surface,
            isReadonly: isReadonly,
            holdsLocalControlLease: viewModel.holdsLocalControlLease
        )
        let detail = LiveSurfaceMirrorCopy.controlStatusDetail(
            surface: surface,
            isReadonly: isReadonly,
            isMissingControlTool: viewModel.isMissingControlTool
        )
        let needsReconnect = isDisconnected || isReconnecting
        let isRemovedTerminal = surface.isTerminalBootFailure || surface.state == .ended
        let showControlAction = !needsReconnect && !isReadonly && surface.state != .paused
        let actionTitle: String? = isRemovedTerminal
            ? (viewModel.closesToDevices ? "기기 목록" : "닫기")
            : (needsReconnect
                ? "다시 연결"
                : (showControlAction ? (viewModel.isControllingLocally ? "돌려주기" : (viewModel.isAwaitingControlClaim ? "넘겨받는 중" : "넘겨받기")) : nil))
        let actionId = isRemovedTerminal
            ? "live-surface-back-to-devices"
            : (needsReconnect ? "live-surface-reconnect-button" : "live-surface-control-toggle")
        let onAction: (() -> Void)? = isRemovedTerminal
            ? { viewModel.closeOverlay(client: client) }
            : (needsReconnect ? {
                if let client {
                    viewModel.connect(surface: surface, client: client)
                }
            } : (showControlAction ? { viewModel.toggleControl() } : nil))
        return NaraNote(
            message: title,
            reason: detail,
            tone: isDisconnected ? .failed : .neutral,
            systemImage: isReadonly && !needsReconnect && surface.state != .paused ? "shield" : nil,
            actionTitle: actionTitle,
            actionIdentifier: actionId,
            onAction: onAction
        )
        .disabled(!isRemovedTerminal && showControlAction && !needsReconnect && !viewModel.isControllingLocally && (viewModel.isAwaitingControlClaim || !viewModel.canControlActiveSurface()))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(needsReconnect ? "live-surface-disconnected-note" : "live-surface-control-footer")
    }

    private func platformImage(from data: Data) -> Image? {
        #if canImport(UIKit)
        guard let image = UIImage(data: data) else { return nil }
        return Image(uiImage: image)
        #elseif canImport(AppKit)
        guard let image = NSImage(data: data) else { return nil }
        return Image(nsImage: image)
        #else
        return nil
        #endif
    }
}
