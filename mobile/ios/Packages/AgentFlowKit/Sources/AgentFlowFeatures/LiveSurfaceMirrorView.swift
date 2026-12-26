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
    public private(set) var sessionScope: MobileScope?

    public var textInputDraft = ""

    private let reconnectSleep: @Sendable (Double) async -> Void
    private var activeSessionId: String?
    private var loadGeneration: UInt64 = 0
    private var socketTask: Task<Void, Never>?
    private var webSocketTask: (any LiveSurfaceWebSocketTask)?
    private var inputCounter: UInt64 = 0
    private var droppedSinceLastAck: UInt64 = 0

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

    public var canDisplayChip: Bool {
        capabilities.surface && !surfaces.isEmpty
    }

    public var chipText: String {
        LiveSurfaceMirrorCopy.chipText(surfaces: surfaces, active: activeSurface)
    }

    public func canControlActiveSurface() -> Bool {
        guard let surface = activeSurface else { return false }
        guard !isReadonly, surface.canControl, !surface.isSensitivePaused else { return false }
        guard surface.state == .live else { return false }
        return capabilities.allowsRemoteControl(kind: surface.kind, scope: sessionScope)
    }

    public func setCaptureToast(_ message: String) {
        statusToast = message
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
            latestFrameData = nil
            latestGeometry = nil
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
            surfaces = list.surfaces
            if activeSurfaceId == nil || !surfaces.contains(where: { $0.surfaceId == activeSurfaceId }) {
                activeSurfaceId = surfaces.first?.surfaceId
            }
            if let current = activeSurface {
                latestGeometry = current.geometry
            }
        } catch {
            guard loadGeneration == gen, activeSessionId == sessionId else { return }
            errorMessage = nil
            surfaces = []
            activeSurfaceId = nil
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
    }

    public func closeOverlay() {
        isShowingOverlay = false
        isShowingTextInput = false
        statusToast = nil
        disconnect()
    }

    public func selectSurface(_ surface: LiveSurfaceSummary, client: (any LiveSurfaceClientProtocol)?) {
        if activeSurfaceId != surface.surfaceId {
            disconnect()
            activeSurfaceId = surface.surfaceId
            latestFrameData = nil
            latestGeometry = surface.geometry
            frameAckState = LiveSurfaceFrameAckState()
            droppedSinceLastAck = 0
            isShowingTextInput = false
        }
        if isShowingOverlay, let client {
            connect(surface: surface, client: client)
        }
    }

    public func disconnect() {
        socketTask?.cancel()
        socketTask = nil
        webSocketTask?.cancel(with: .normalClosure, reason: nil)
        webSocketTask = nil
        isConnecting = false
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
                            if case .ended(let endedId, _, _, _) = event, endedId == surfaceId {
                                return
                            }
                        @unknown default:
                            break
                        }
                    }
                    if !receivedReady {
                        self.updateSurfaceState(surfaceId: surfaceId, state: .reconnecting)
                    }
                } catch {
                    if Task.isCancelled {
                        return
                    }
                    self.webSocketTask?.cancel(with: .goingAway, reason: nil)
                    self.webSocketTask = nil
                    self.isConnecting = false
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
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
            surfaces[index] = LiveSurfaceSummary(
                surfaceId: current.surfaceId,
                sessionId: current.sessionId,
                kind: kind == .unknown ? current.kind : kind,
                state: state == .unknown ? current.state : state,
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
        case .state(let surfaceId, let state, let generation, let lastFrameAt, _, let reasonCode, let message):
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
                lastFrameAt: lastFrameAt ?? current.lastFrameAt,
                activeViewers: current.activeViewers,
                generation: generation,
                reasonCode: reasonCode,
                message: message
            )
        case .controlChanged(let surfaceId, let epoch, let owner, let label, let canControl, _):
            guard let index = surfaces.firstIndex(where: { $0.surfaceId == surfaceId }) else { return }
            let current = surfaces[index]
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
        case .error(let code, let message, _, _, _):
            if code == LiveSurfaceContract.errorStaleControlEpoch {
                statusToast = "다른 곳에서 제어권이 바뀌었어요. 다시 넘겨받아 주세요."
            } else if code == LiveSurfaceContract.errorSensitiveScreen {
                statusToast = "인증 화면이 있어 일시 정지됐어요."
            } else {
                statusToast = message.isEmpty ? "요청을 처리하지 못했어요." : message
            }
        case .ended(let surfaceId, _, let reasonCode, let message):
            updateSurfaceState(surfaceId: surfaceId, state: .ended, reasonCode: reasonCode, message: message)
        case .inputAck, .unknown:
            break
        }
    }

    public func toggleControl() {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = "이 기기에서는 보기만 할 수 있어요"
            return
        }
        inputCounter &+= 1
        if surface.controlOwner == .user {
            if let text = LiveSurfaceClientMessageEncoder.controlRelease(controlEpoch: surface.controlEpoch) {
                sendTextFrame(text)
            }
        } else {
            if let text = LiveSurfaceClientMessageEncoder.controlClaim(
                requestId: "req-\(inputCounter)",
                expectedEpoch: surface.controlEpoch
            ) {
                sendTextFrame(text)
            }
        }
    }

    public func sendTap(x: Double, y: Double) {
        guard let surface = activeSurface else { return }
        let point = LiveSurfaceNormalizedPoint(x: x, y: y)
        guard surface.controlOwner == .user else {
            statusToast = canControlActiveSurface() ? "넘겨받기를 누르면 직접 다룰 수 있어요" : "이 기기에서는 보기만 할 수 있어요"
            return
        }
        if let err = LiveSurfaceInputValidator.validateTap(
            point: point,
            controlEpoch: surface.controlEpoch,
            canControl: canControlActiveSurface()
        ) {
            statusToast = err == .readOnlyForbidden ? "이 기기에서는 보기만 할 수 있어요" : "입력을 보내지 못했어요"
            return
        }
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.tap(
            inputId: "inp-\(inputCounter)",
            controlEpoch: surface.controlEpoch,
            point: point
        ) {
            sendTextFrame(text)
        }
    }

    public func sendSwipe(startX: Double, startY: Double, endX: Double, endY: Double) {
        guard let surface = activeSurface, surface.controlOwner == .user else { return }
        let start = LiveSurfaceNormalizedPoint(x: startX, y: startY)
        let end = LiveSurfaceNormalizedPoint(x: endX, y: endY)
        guard LiveSurfaceInputValidator.validateSwipe(
            start: start,
            end: end,
            controlEpoch: surface.controlEpoch,
            canControl: canControlActiveSurface()
        ) == nil else {
            return
        }
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.swipe(
            inputId: "inp-\(inputCounter)",
            controlEpoch: surface.controlEpoch,
            start: start,
            end: end
        ) {
            sendTextFrame(text)
        }
    }

    public func sendKey(_ key: LiveSurfaceKey) {
        guard let surface = activeSurface else { return }
        guard canControlActiveSurface() else {
            statusToast = "이 기기에서는 보기만 할 수 있어요"
            return
        }
        guard surface.controlOwner == .user else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return
        }
        if let err = LiveSurfaceInputValidator.validateKey(
            key,
            kind: surface.kind,
            controlEpoch: surface.controlEpoch,
            canControl: canControlActiveSurface()
        ) {
            if err == .backUnsupported {
                return
            }
            statusToast = "이 기기에서는 보기만 할 수 있어요"
            return
        }
        inputCounter &+= 1
        if let text = LiveSurfaceClientMessageEncoder.key(
            inputId: "inp-\(inputCounter)",
            controlEpoch: surface.controlEpoch,
            key: key
        ) {
            sendTextFrame(text)
        }
    }

    public func openTextInput() {
        guard canControlActiveSurface() else {
            statusToast = "이 기기에서는 보기만 할 수 있어요"
            return
        }
        guard activeSurface?.controlOwner == .user else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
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
            statusToast = "이 기기에서는 보기만 할 수 있어요"
            return false
        }
        guard surface.controlOwner == .user else {
            statusToast = "넘겨받기를 누르면 직접 다룰 수 있어요"
            return false
        }
        let trimmed = textInputDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            statusToast = "넣을 글을 먼저 적어 주세요"
            return false
        }
        if let err = LiveSurfaceInputValidator.validateText(
            trimmed,
            isComposing: isComposing,
            actionComposing: isComposing,
            controlEpoch: surface.controlEpoch,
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
        guard let text = LiveSurfaceClientMessageEncoder.text(
            inputId: "inp-\(inputCounter)",
            controlEpoch: surface.controlEpoch,
            value: trimmed
        ) else {
            return false
        }
        do {
            try await ws.send(.string(text))
            textInputDraft = ""
            statusToast = "글자를 넣었어요"
            return true
        } catch {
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
            .frame(minHeight: AgentFlowComponentSize.controlSm)
            .background(palette.s1, in: Capsule())
            .overlay(Capsule().stroke(palette.line, lineWidth: AgentFlowBorder.hairline))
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
        let isReadonly = viewModel.isReadonly || surface?.canControl != true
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
                        action: { viewModel.closeOverlay() }
                    ),
                    actions: headActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected || isReconnecting),
                    overflowActions: overflowActions(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected || isReconnecting)
                )

                Divider().overlay(palette.line)

                if let toast = viewModel.statusToast, !toast.isEmpty {
                    NaraNote(message: toast, tone: .neutral)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.top, AgentFlowSpace.u2)
                        .accessibilityIdentifier("live-surface-toast")
                }

                Spacer(minLength: AgentFlowSpace.u2)

                frameViewport(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected, isReconnecting: isReconnecting, palette: palette)
                    .padding(.horizontal, AgentFlowSpace.u4)

                Spacer(minLength: AgentFlowSpace.u2)

                if viewModel.isShowingTextInput && !isReadonly && !isDisconnected && !isReconnecting && !surface.isSensitivePaused {
                    textInputBar(surface: surface, palette: palette)
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowSpace.u2)
                }

                controlFooter(surface: surface, isReadonly: isReadonly, isDisconnected: isDisconnected, isReconnecting: isReconnecting, palette: palette)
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
        guard !isReadonly && !isDisconnected else { return [] }
        var list: [NaraHeadAction] = [
            NaraHeadAction(
                id: "live-surface-key-home",
                systemImage: "house",
                label: "홈",
                action: { viewModel.sendKey(.home) }
            )
        ]
        if surface.kind.supportsBackButton {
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
        var list: [NaraHeadAction] = [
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
        ]
        if !isReadonly && !isDisconnected && !surface.isSensitivePaused {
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
                action: { viewModel.closeOverlay() }
            )
        )
        return list
    }

    @ViewBuilder
    private func frameViewport(
        surface: LiveSurfaceSummary,
        isReadonly: Bool,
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
                        .stroke(palette.line, lineWidth: AgentFlowBorder.hairline)
                )

            if let data = viewModel.latestFrameData, let image = platformImage(from: data) {
                GeometryReader { proxy in
                    let size = proxy.size
                    image
                        .resizable()
                        .scaledToFit()
                        .frame(width: size.width, height: size.height)
                        .opacity((isDisconnected || isReconnecting || surface.isSensitivePaused) ? 0.35 : 1.0)
                        .contentShape(Rectangle())
                        .allowsHitTesting(!isDisconnected && !isReconnecting && !surface.isSensitivePaused)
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
                NaraNote(
                    message: "인증 화면이 있어 일시 정지됐어요",
                    reason: "비밀번호·인증 화면은 원격으로 보이지 않아요.",
                    tone: .neutral
                )
                .padding(AgentFlowSpace.u4)
                .accessibilityIdentifier("live-surface-sensitive-note")
            } else if isDisconnected || isReconnecting {
                NaraNote(
                    message: isDisconnected ? "연결이 끊겼어요" : "다시 연결하는 중",
                    reason: LiveSurfaceMirrorCopy.controlStatusDetail(surface: surface, isReadonly: isReadonly),
                    tone: isDisconnected ? .failed : .neutral,
                    actionTitle: "다시 연결",
                    actionIdentifier: "live-surface-reconnect-button",
                    onAction: {
                        if let client {
                            viewModel.connect(surface: surface, client: client)
                        }
                    }
                )
                .padding(AgentFlowSpace.u4)
                .accessibilityIdentifier("live-surface-disconnected-note")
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
                        .stroke(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .accessibilityIdentifier("live-surface-text-input")
            Button("넣기") {
                Task {
                    await viewModel.submitTextInput()
                }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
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
        isReconnecting: Bool,
        palette: AgentFlowPalette
    ) -> some View {
        let title = LiveSurfaceMirrorCopy.controlStatusTitle(surface: surface, isReadonly: isReadonly)
        let detail = LiveSurfaceMirrorCopy.controlStatusDetail(surface: surface, isReadonly: isReadonly)
        let needsReconnect = isDisconnected || isReconnecting
        let showControlAction = !needsReconnect && !isReadonly && !surface.isSensitivePaused
        return NaraNote(
            message: title,
            reason: detail,
            tone: isDisconnected ? .failed : .neutral,
            actionTitle: needsReconnect ? "다시 연결" : (showControlAction ? (surface.controlOwner == .user ? "돌려주기" : "넘겨받기") : nil),
            actionIdentifier: needsReconnect ? "live-surface-footer-reconnect" : "live-surface-control-toggle",
            onAction: needsReconnect ? {
                if let client {
                    viewModel.connect(surface: surface, client: client)
                }
            } : (showControlAction ? { viewModel.toggleControl() } : nil)
        )
        .accessibilityIdentifier("live-surface-control-footer")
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
