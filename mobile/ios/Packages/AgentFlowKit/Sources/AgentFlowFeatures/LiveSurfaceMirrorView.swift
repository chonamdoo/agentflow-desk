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

@MainActor
@Observable
public final class LiveSurfaceMirrorViewModel {
    public private(set) var capabilities = LiveSurfaceCapabilities()
    public private(set) var surfaces: [LiveSurfaceSummary] = []
    public private(set) var activeSurfaceId: String?
    public private(set) var frameAckState = LiveSurfaceFrameAckState()
    public private(set) var latestFrameData: Data?
    public private(set) var latestGeometry: LiveSurfaceGeometry?
    public private(set) var isShowingOverlay = false
    public private(set) var isShowingTextInput = false
    public private(set) var statusToast: String?
    public private(set) var errorMessage: String?
    public private(set) var isConnecting = false
    public private(set) var isAuthRevoked = false
    public private(set) var holdsLocalControlLease = false
    public private(set) var sessionScope: MobileScope?
    public private(set) var pendingTextInputId: String?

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

    private let reconnectSleep: @Sendable (Double) async -> Void
    private var activeSessionId: String?
    private var loadGeneration: UInt64 = 0
    private var socketTask: Task<Void, Never>?
    private var webSocketTask: (any LiveSurfaceWebSocketTask)?
    private var inputCounter: UInt64 = 0
    private var droppedSinceLastAck: UInt64 = 0
    private var pendingControlClaimId: String?
    private var pendingControlClaimPrevEpoch: UInt64?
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

    public var isReadonly: Bool {
        sessionScope != .standard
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

    public var canCaptureCurrentFrame: Bool {
        guard let surface = activeSurface, latestFrameData != nil else { return false }
        return !isAuthRevoked
            && !surface.isSensitivePaused
            && !surface.isDeviceLockedPaused
            && surface.state != .reconnecting
            && surface.state != .error
            && surface.state != .ended
    }

    public var chipText: String {
        LiveSurfaceMirrorCopy.chipText(surfaces: surfaces, active: activeSurface)
    }

    public func canControlActiveSurface() -> Bool {
        guard let surface = activeSurface else { return false }
        guard !isReadonly, !isAuthRevoked, surface.canControl else { return false }
        guard !surface.isSensitivePaused, !surface.isDeviceLockedPaused else { return false }
        guard surface.state == .live else { return false }
        return capabilities.allowsRemoteControl(kind: surface.kind, scope: sessionScope)
    }

    public func setCaptureToast(_ message: String) {
        statusToast = message
    }

    private func clearLocalControlLease() {
        holdsLocalControlLease = false
        pendingControlClaimId = nil
        pendingControlClaimPrevEpoch = nil
        localControlEpoch = nil
    }

    private func clearFrameAndPendingState() {
        latestFrameData = nil
        pendingTextInputId = nil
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

    private static func localizedEndedMessage(_ raw: String?) -> String {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines),
              !trimmed.isEmpty else {
            return "실행 화면이 종료되었어요."
        }
        let hasHangul = trimmed.unicodeScalars.contains { scalar in
            (0xAC00...0xD7AF).contains(scalar.value)
        }
        return hasHangul ? trimmed : "실행 화면이 종료되었어요."
    }

    private static func currentISOTimestamp() -> String {
        let formatter = ISO8601DateFormatter()
        formatter.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return formatter.string(from: Date())
    }

    public func load(
        sessionId: String,
        scope: MobileScope?,
        capabilities cachedCapabilities: LiveSurfaceCapabilities? = nil,
        client: (any LiveSurfaceClientProtocol)?
    ) async {
        loadGeneration &+= 1
        let gen = loadGeneration
        sessionScope = scope
        if activeSessionId != sessionId {
            disconnect()
            surfaces = []
            activeSurfaceId = nil
            clearFrameAndPendingState()
            latestGeometry = nil
            isAuthRevoked = false
            errorMessage = nil
            activeSessionId = sessionId
        }
        guard let client else {
            capabilities = cachedCapabilities ?? LiveSurfaceCapabilities()
            surfaces = []
            activeSurfaceId = nil
            return
        }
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
                surfaces = []
                activeSurfaceId = nil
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
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "이 실행 화면을 볼 권한이 없어요."
            } else if Self.isTerminalTicketError(error) {
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "실행 화면 정보를 찾지 못했어요."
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
                isShowingOverlay = false
            } else if Self.isTerminalTicketError(error) {
                disconnect()
                surfaces = []
                activeSurfaceId = nil
                clearFrameAndPendingState()
                errorMessage = "실행 화면이 닫혔어요."
                isShowingOverlay = false
            }
        }
    }

    private func applyRefreshedList(_ incoming: [LiveSurfaceSummary]) {
        let previousActiveId = activeSurfaceId
        surfaces = incoming
        if let previousActiveId, incoming.contains(where: { $0.surfaceId == previousActiveId }) {
            activeSurfaceId = previousActiveId
        } else {
            activeSurfaceId = incoming.first?.surfaceId
            if previousActiveId != activeSurfaceId {
                clearFrameAndPendingState()
            }
        }
        if let current = activeSurface {
            latestGeometry = current.geometry
        } else {
            latestGeometry = nil
            if isShowingOverlay {
                if errorMessage == nil {
                    errorMessage = "실행 화면이 종료되었어요."
                }
                disconnect()
                isShowingOverlay = false
            }
        }
    }

    public func openOverlay(client: (any LiveSurfaceClientProtocol)?) {
        guard canDisplayChip else { return }
        isShowingOverlay = true
        statusToast = nil
        errorMessage = nil
        if let current = activeSurface, let client {
            connect(surface: current, client: client)
        }
        if let client {
            Task { [weak self] in
                await self?.refreshSurfaces(client: client)
            }
        }
    }

    public func closeOverlay(client: (any LiveSurfaceClientProtocol)? = nil) {
        isShowingOverlay = false
        isShowingTextInput = false
        pausedForBackground = false
        statusToast = nil
        disconnect()
        if let client {
            Task { [weak self] in
                await self?.refreshSurfaces(client: client)
            }
        }
    }

    public func selectSurface(_ surface: LiveSurfaceSummary, client: (any LiveSurfaceClientProtocol)?) {
        if activeSurfaceId != surface.surfaceId {
            disconnect()
            activeSurfaceId = surface.surfaceId
            clearFrameAndPendingState()
            latestGeometry = surface.geometry
            frameAckState = LiveSurfaceFrameAckState()
            droppedSinceLastAck = 0
            isShowingTextInput = false
        }
        if isShowingOverlay, let client {
            connect(surface: surface, client: client)
        }
    }

    public func handleScenePhase(_ phase: ScenePhase, client: (any LiveSurfaceClientProtocol)?) {
        switch phase {
        case .background:
            guard isShowingOverlay, webSocketTask != nil, !pausedForBackground else { return }
            pausedForBackground = true
            if let pause = LiveSurfaceClientMessageEncoder.pause(reason: .backgrounded) {
                sendTextFrame(pause)
            }
        case .inactive:
            break
        case .active:
            let wasPaused = pausedForBackground
            pausedForBackground = false
            Task { [weak self] in
                guard let self else { return }
                await self.refreshSurfaces(client: client)
                guard self.isShowingOverlay else { return }
                if wasPaused, self.webSocketTask != nil {
                    if let resume = LiveSurfaceClientMessageEncoder.resume() {
                        self.sendTextFrame(resume)
                    }
                } else if self.webSocketTask == nil, let current = self.activeSurface, let client {
                    self.connect(surface: current, client: client)
                }
            }
        @unknown default:
            break
        }
    }

    public func disconnect() {
        socketTask?.cancel()
        socketTask = nil
        webSocketTask?.cancel(with: .normalClosure, reason: nil)
        webSocketTask = nil
        isConnecting = false
        clearLocalControlLease()
        pendingTextInputId = nil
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
        clearFrameAndPendingState()
        surfaces.removeAll { $0.surfaceId == surfaceId }
        if activeSurfaceId == surfaceId {
            activeSurfaceId = surfaces.first?.surfaceId
        }
        if authRevoked {
            isAuthRevoked = true
            surfaces = []
            activeSurfaceId = nil
        }
        errorMessage = message
        isShowingOverlay = false
        await refreshSurfaces(client: client)
    }

    public func connect(surface: LiveSurfaceSummary, client: any LiveSurfaceClientProtocol) {
        disconnect()
        let surfaceId = surface.surfaceId
        isConnecting = true
        errorMessage = nil
        frameAckState = LiveSurfaceFrameAckState()
        droppedSinceLastAck = 0

        socketTask = Task { [weak self] in
            guard let self else { return }
            var delaySeconds = 0.5
            while !Task.isCancelled {
                do {
                    let ticket = try await client.issueTicket(surfaceId: surfaceId)
                    guard !Task.isCancelled else { return }
                    guard let url = await client.webSocketURL(surfaceId: surfaceId, ticket: ticket.ticket) else {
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
                    var receivedReady = false
                    while !Task.isCancelled {
                        let msg = try await ws.receive()
                        switch msg {
                        case .data(let data):
                            self.handleBinaryFrame(data)
                        case .string(let text):
                            let event = LiveSurfaceEventDecoder.decode(from: Data(text.utf8))
                            if case .ready = event {
                                receivedReady = true
                                delaySeconds = 0.5
                            }
                            self.handleServerEvent(event)
                            if case .ended(let endedId, _, _, let endMessage) = event, endedId == surfaceId {
                                await self.handleTerminalDisconnect(
                                    surfaceId: surfaceId,
                                    authRevoked: false,
                                    message: Self.localizedEndedMessage(endMessage),
                                    client: client
                                )
                                return
                            }
                            if case .error(let code, let errMessage, _, _, _) = event,
                               Self.authRevokedErrorCodes.contains(code.lowercased()) {
                                await self.handleTerminalDisconnect(
                                    surfaceId: surfaceId,
                                    authRevoked: true,
                                    message: errMessage.isEmpty ? "이 실행 화면을 볼 권한이 없어요." : errMessage,
                                    client: client
                                )
                                return
                            }
                        @unknown default:
                            break
                        }
                    }
                    if !receivedReady {
                        self.clearFrameAndPendingState()
                        self.updateSurfaceState(surfaceId: surfaceId, state: .reconnecting)
                    }
                } catch {
                    if Task.isCancelled {
                        return
                    }
                    if Self.isTerminalTicketError(error) {
                        let revoked = Self.isAuthRevokedError(error)
                        let message = revoked ? "이 실행 화면을 볼 권한이 없어요." : "실행 화면이 종료되었어요."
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
                    self.clearFrameAndPendingState()
                    if self.activeSurface?.surfaceId == surfaceId && self.activeSurface?.state == .ended {
                        return
                    }
                    self.updateSurfaceState(surfaceId: surfaceId, state: .reconnecting)
                }
                if Task.isCancelled {
                    return
                }
                await self.reconnectSleep(delaySeconds)
                delaySeconds = min(15.0, delaySeconds * 2.0)
            }
        }
    }

    public func handleBinaryFrame(_ data: Data) {
        if activeSurface?.isSensitivePaused == true || isAuthRevoked {
            latestFrameData = nil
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
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            let nextState = state == .unknown ? current.state : state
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
                reasonCode: current.reasonCode,
                message: current.message
            )
            if let geometry { latestGeometry = geometry }
        case .state(let surfaceId, let state, let generation, let lastFrameAt, let pauseReason, let reasonCode, let message):
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            let resolvedReason = reasonCode ?? (pauseReason == .sensitiveScreen ? LiveSurfaceContract.errorSensitiveScreen : (pauseReason == .deviceLocked ? LiveSurfaceContract.errorDeviceLocked : nil))
            if state == .paused && resolvedReason == LiveSurfaceContract.errorSensitiveScreen
                || state == .error
                || state == .ended {
                clearFrameAndPendingState()
            } else if state == .paused && resolvedReason == LiveSurfaceContract.errorDeviceLocked {
                clearLocalControlLease()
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
        case .controlChanged(let surfaceId, let epoch, let owner, let label, let canControl, let previousEpoch):
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            if !canControl || owner != .user {
                clearLocalControlLease()
            } else if surfaceId == activeSurfaceId {
                let claimMatched = pendingControlClaimId != nil
                    && (previousEpoch == nil || pendingControlClaimPrevEpoch == nil || previousEpoch == pendingControlClaimPrevEpoch)
                if claimMatched {
                    holdsLocalControlLease = true
                    localControlEpoch = epoch
                } else {
                    holdsLocalControlLease = false
                    localControlEpoch = nil
                }
                pendingControlClaimId = nil
                pendingControlClaimPrevEpoch = nil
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
        case .geometry(let surfaceId, _, let geometry):
            if surfaceId == activeSurface?.surfaceId {
                latestGeometry = geometry
            }
        case .inputAck(let inputId, _, let accepted):
            guard inputId == pendingTextInputId else { break }
            pendingTextInputId = nil
            if accepted {
                textInputDraft = ""
                statusToast = "글자를 넣었어요"
            } else {
                statusToast = "글자를 넣지 못했어요"
            }
        case .error(let code, let message, _, _, let inputId):
            if let inputId, inputId == pendingTextInputId {
                pendingTextInputId = nil
            }
            if code == LiveSurfaceContract.errorStaleControlEpoch {
                clearLocalControlLease()
                statusToast = "다른 곳에서 제어권이 바뀌었어요. 다시 넘겨받아 주세요."
            } else if code == LiveSurfaceContract.errorSensitiveScreen {
                clearFrameAndPendingState()
                statusToast = "인증 화면이 있어 일시 정지됐어요."
            } else if code == LiveSurfaceContract.errorDeviceLocked {
                clearLocalControlLease()
                statusToast = "기기가 잠겨 있어요."
            } else if Self.authRevokedErrorCodes.contains(code.lowercased()) {
                clearFrameAndPendingState()
                isAuthRevoked = true
                errorMessage = message.isEmpty ? "이 실행 화면을 볼 권한이 없어요." : message
            } else {
                statusToast = message.isEmpty ? "요청을 처리하지 못했어요." : message
            }
        case .ended(let surfaceId, _, let reasonCode, let message):
            clearFrameAndPendingState()
            updateSurfaceState(surfaceId: surfaceId, state: .ended, reasonCode: reasonCode, message: message)
        case .unknown:
            break
        }
    }

    public func toggleControl() {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = surface.isDeviceLockedPaused ? "기기가 잠겨 있어요." : "이 기기에서는 보기만 할 수 있어요"
            return
        }
        inputCounter &+= 1
        if isControllingLocally {
            let epoch = localControlEpoch ?? surface.controlEpoch
            clearLocalControlLease()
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
            statusToast = canControlActiveSurface() ? "넘겨받기를 누르면 직접 다룰 수 있어요" : "이 기기에서는 보기만 할 수 있어요"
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

    public func sendKey(_ key: LiveSurfaceKey) {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = surface.isDeviceLockedPaused ? "기기가 잠겨 있어요." : "이 기기에서는 보기만 할 수 있어요"
            return
        }
        guard isControllingLocally else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return
        }
        if key == .home && !surface.actions.home { return }
        if key == .back && !surface.actions.back { return }
        if key == .enter && !surface.actions.enter { return }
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
            statusToast = surface.isDeviceLockedPaused ? "기기가 잠겨 있어요." : "이 기기에서는 보기만 할 수 있어요"
            return
        }
        guard isControllingLocally else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return
        }
        guard surface.actions.unicodeText else {
            statusToast = "이 화면에서는 글자 입력을 지원하지 않아요"
            return
        }
        isShowingTextInput = true
    }

    public func closeTextInput() {
        isShowingTextInput = false
    }

    @discardableResult
    public func submitTextInput(isComposing: Bool = false) async -> Bool {
        guard let surface = activeSurface else { return false }
        guard canControlActiveSurface() else {
            statusToast = surface.isDeviceLockedPaused ? "기기가 잠겨 있어요." : "이 기기에서는 보기만 할 수 있어요"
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
            .background(palette.s1, in: Capsule())
            .overlay(Capsule().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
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

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let surface = viewModel.activeSurface
        let isReadonly = viewModel.isReadonly || viewModel.isAuthRevoked || surface?.canControl != true
        let isDisconnected = surface?.state == .error || surface?.state == .ended
        let isReconnecting = surface?.state == .reconnecting || viewModel.isConnecting

        VStack(spacing: 0) {
            if let surface {
                NaraHead(
                    title: surface.displayName,
                    leading: NaraHeadAction(
                        id: "live-surface-close",
                        systemImage: "xmark",
                        label: "닫기",
                        action: { viewModel.closeOverlay(client: client) }
                    ),
                    actions: headActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected || isReconnecting),
                    overflowActions: overflowActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected || isReconnecting)
                )

                Divider().overlay(palette.line)

                if let error = viewModel.errorMessage, !error.isEmpty {
                    NaraNote(message: error, tone: .failed)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-error-banner")
                }

                if let toast = viewModel.statusToast, !toast.isEmpty {
                    NaraNote(message: toast, tone: .neutral)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-toast")
                }

                Spacer(minLength: AgentFlowSpace.u2)

                frameViewport(surface: surface, isDisconnected: isDisconnected, isReconnecting: isReconnecting, palette: palette)
                    .padding(.horizontal, AgentFlowSpace.u4)

                Spacer(minLength: AgentFlowSpace.u2)

                if viewModel.isShowingTextInput
                    && !isReadonly
                    && !isDisconnected
                    && !isReconnecting
                    && !surface.isSensitivePaused
                    && !surface.isDeviceLockedPaused
                    && surface.actions.unicodeText {
                    textInputBar(surface: surface, palette: palette)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u2)
                }

                controlFooter(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected, isReconnecting: isReconnecting)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.bottom, AgentFlowSpace.u4)
            }
        }
        .background(palette.bg.ignoresSafeArea())
        .accessibilityIdentifier("live-surface-mirror-overlay")
    }

    private func headActions(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool
    ) -> [NaraHeadAction] {
        guard !isReadonly && !isDisconnected && !surface.isSensitivePaused && !surface.isDeviceLockedPaused else { return [] }
        var list: [NaraHeadAction] = []
        if surface.actions.home {
            list.append(
                NaraHeadAction(
                    id: "live-surface-key-home",
                    systemImage: "house",
                    label: "홈",
                    action: { viewModel.sendKey(.home) }
                )
            )
        }
        if surface.actions.back {
            list.append(
                NaraHeadAction(
                    id: "live-surface-key-back",
                    systemImage: "chevron.left",
                    label: "뒤로",
                    action: { viewModel.sendKey(.back) }
                )
            )
        }
        return list
    }

    private func overflowActions(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
        isDisconnected: Bool
    ) -> [NaraHeadAction] {
        var list: [NaraHeadAction] = []
        if viewModel.canCaptureCurrentFrame {
            list.append(
                NaraHeadAction(
                    id: "live-surface-capture",
                    systemImage: "photo",
                    label: "화면 캡처",
                    action: {
                        if let data = viewModel.latestFrameData, let onCaptureScreenshot {
                            onCaptureScreenshot(data)
                        } else {
                            viewModel.setCaptureToast("저장할 화면이 아직 없어요")
                        }
                    }
                )
            )
        }
        if !isReadonly && !isDisconnected && !surface.isSensitivePaused && !surface.isDeviceLockedPaused && surface.actions.unicodeText {
            list.append(
                NaraHeadAction(
                    id: "live-surface-open-text",
                    systemImage: "keyboard",
                    label: "글자 입력",
                    action: { viewModel.openTextInput() }
                )
            )
        }
        if viewModel.surfaces.count > 1 {
            for candidate in viewModel.surfaces where candidate.surfaceId != surface.surfaceId {
                list.append(
                    NaraHeadAction(
                        id: "live-surface-switch-\(candidate.surfaceId)",
                        systemImage: candidate.kind.systemIconName,
                        label: "기기 바꾸기: \(candidate.displayName)",
                        action: { viewModel.selectSurface(candidate, client: client) }
                    )
                )
            }
        }
        list.append(
            NaraHeadAction(
                id: "live-surface-menu-close",
                systemImage: "xmark.circle",
                label: "닫기",
                action: { viewModel.closeOverlay(client: client) }
            )
        )
        return list
    }

    @ViewBuilder
    private func frameViewport(
        surface: LiveSurfaceSummary,
        isDisconnected: Bool,
        isReconnecting: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let ratio = (viewModel.latestGeometry ?? surface.geometry)?.aspectRatio ?? (9.0 / 19.5)
        ZStack {
            RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                .fill(palette.s1)
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )

            if !surface.isSensitivePaused,
               !viewModel.isAuthRevoked,
               let data = viewModel.latestFrameData,
               let image = platformImage(from: data) {
                GeometryReader { proxy in
                    let size = proxy.size
                    image
                        .resizable()
                        .scaledToFit()
                        .frame(width: size.width, height: size.height)
                        .opacity((isDisconnected || isReconnecting || surface.isDeviceLockedPaused) ? 0.35 : 1.0)
                        .contentShape(Rectangle())
                        .allowsHitTesting(!isDisconnected && !isReconnecting && !surface.isDeviceLockedPaused)
                        .gesture(
                            DragGesture(minimumDistance: 0)
                                .onEnded { value in
                                    guard size.width > 0, size.height > 0 else { return }
                                    let sx = Double(value.startLocation.x / size.width)
                                    let sy = Double(value.startLocation.y / size.height)
                                    let ex = Double(value.location.x / size.width)
                                    let ey = Double(value.location.y / size.height)
                                    if hypot(ex - sx, ey - sy) < 0.03 {
                                        viewModel.sendTap(x: ex, y: ey)
                                    } else {
                                        viewModel.sendSwipe(startX: sx, startY: sy, endX: ex, endY: ey)
                                    }
                                }
                        )
                }
                .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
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
            } else if viewModel.latestFrameData == nil && (isDisconnected || isReconnecting) {
                VStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: isDisconnected ? "wifi.slash" : "arrow.triangle.2.circlepath")
                        .font(.system(size: AgentFlowComponentSize.iconLg, weight: .medium))
                        .foregroundStyle(palette.fg3)
                    Text(isDisconnected ? "연결이 끊겼어요" : "다시 연결하는 중")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            } else if viewModel.latestFrameData == nil {
                VStack(spacing: AgentFlowSpace.u2) {
                    ProgressView()
                    Text("화면을 불러오는 중")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
            }
        }
        .aspectRatio(ratio, contentMode: .fit)
        .accessibilityIdentifier("live-surface-viewport")
    }

    private func textInputBar(surface: LiveSurfaceSummary, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            TextField("\(surface.displayName)에 넣을 글", text: $viewModel.textInputDraft)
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
        let detail = LiveSurfaceMirrorCopy.controlStatusDetail(surface: surface, isReadonly: isReadonly)
        let needsReconnect = isDisconnected || isReconnecting
        let showControlAction = !needsReconnect && !isReadonly && !surface.isSensitivePaused && !surface.isDeviceLockedPaused
        return NaraNote(
            message: title,
            reason: detail,
            tone: isDisconnected ? .failed : .neutral,
            actionTitle: needsReconnect ? "다시 연결" : (showControlAction ? (viewModel.isControllingLocally ? "돌려주기" : (viewModel.isAwaitingControlClaim ? "넘겨받는 중" : "넘겨받기")) : nil),
            actionIdentifier: needsReconnect ? "live-surface-reconnect-button" : "live-surface-control-toggle",
            onAction: needsReconnect ? {
                if let client {
                    viewModel.connect(surface: surface, client: client)
                }
            } : (showControlAction ? { viewModel.toggleControl() } : nil)
        )
        .disabled(showControlAction && !needsReconnect && !viewModel.isControllingLocally && viewModel.isAwaitingControlClaim)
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
