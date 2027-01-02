import AgentFlowDomain
import SwiftUI

public enum NaraLiveActivityDot: Equatable, Sendable {
    case live
    case reconnecting
    case disconnected
}

public enum NaraLiveActivityState: Equatable, Sendable {
    case hidden
    case devicesOnly(
        count: Int,
        label: String,
        iconName: String,
        statusDot: NaraLiveActivityDot,
        accessibilityLabel: String
    )
    case agentsOnly(
        activeCount: Int,
        totalCount: Int,
        label: String,
        accessibilityLabel: String
    )
    case both(
        deviceCount: Int,
        deviceIconName: String,
        deviceStatusDot: NaraLiveActivityDot,
        deviceAccessibilityLabel: String,
        activeAgentCount: Int,
        totalAgentCount: Int,
        agentsAccessibilityLabel: String
    )

    public static func resolve(
        deviceCount: Int,
        activeDeviceName: String?,
        deviceIconName: String = "iphone",
        deviceStatusDot: NaraLiveActivityDot = .live,
        activeAgentCount: Int,
        totalAgentCount: Int,
        isKeyboardVisible: Bool = false,
        isHiddenByDock: Bool = false
    ) -> NaraLiveActivityState {
        if isKeyboardVisible || isHiddenByDock {
            return .hidden
        }
        let clampedDevices = max(0, deviceCount)
        let clampedActive = max(0, activeAgentCount)
        let clampedTotal = max(clampedActive, totalAgentCount)
        let hasDevices = clampedDevices > 0
        let hasAgents = clampedActive > 0

        if !hasDevices && !hasAgents {
            return .hidden
        }

        let trimmedName = activeDeviceName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        let resolvedDeviceLabel: String = {
            if clampedDevices == 1 {
                return trimmedName.isEmpty ? "기기 1대 열림" : trimmedName
            }
            return "기기 \(clampedDevices)대 열림"
        }()
        let resolvedIcon = clampedDevices > 1 ? "iphone" : deviceIconName
        let deviceA11y = "\(resolvedDeviceLabel), 실행 화면 열기"
        let agentsA11y = "에이전트 \(clampedTotal)개 중 \(clampedActive)개 실행 중"

        if hasDevices && hasAgents {
            return .both(
                deviceCount: clampedDevices,
                deviceIconName: resolvedIcon,
                deviceStatusDot: deviceStatusDot,
                deviceAccessibilityLabel: deviceA11y,
                activeAgentCount: clampedActive,
                totalAgentCount: clampedTotal,
                agentsAccessibilityLabel: agentsA11y
            )
        }
        if hasDevices {
            return .devicesOnly(
                count: clampedDevices,
                label: resolvedDeviceLabel,
                iconName: resolvedIcon,
                statusDot: deviceStatusDot,
                accessibilityLabel: deviceA11y
            )
        }
        return .agentsOnly(
            activeCount: clampedActive,
            totalCount: clampedTotal,
            label: "\(clampedActive)/\(clampedTotal) 실행 중",
            accessibilityLabel: agentsA11y
        )
    }
}

public struct NaraLiveActivityPill: View {
    @Environment(\.colorScheme) private var colorScheme
    private let state: NaraLiveActivityState
    private let onOpenDevices: () -> Void
    private let onOpenAgents: () -> Void

    public init(
        state: NaraLiveActivityState,
        onOpenDevices: @escaping () -> Void,
        onOpenAgents: @escaping () -> Void
    ) {
        self.state = state
        self.onOpenDevices = onOpenDevices
        self.onOpenAgents = onOpenAgents
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        switch state {
        case .hidden:
            EmptyView()
        case .devicesOnly(_, let label, let iconName, let dot, let a11y):
            pillContainer(palette: palette) {
                deviceButton(
                    iconName: iconName,
                    label: label,
                    dot: dot,
                    accessibilityLabel: a11y,
                    palette: palette
                )
            }
        case .agentsOnly(_, _, let label, let a11y):
            pillContainer(palette: palette) {
                agentsButton(
                    label: label,
                    accessibilityLabel: a11y,
                    palette: palette
                )
            }
        case .both(let deviceCount, let iconName, let dot, let deviceA11y, let activeCount, let totalCount, let agentsA11y):
            pillContainer(palette: palette) {
                HStack(spacing: 0) {
                    deviceButton(
                        iconName: iconName,
                        label: "\(deviceCount)",
                        dot: dot,
                        accessibilityLabel: deviceA11y,
                        palette: palette
                    )
                    Rectangle()
                        .fill(palette.line)
                        .frame(width: AgentFlowBorder.hairline, height: AgentFlowSpace.u4)
                        .accessibilityHidden(true)
                    agentsButton(
                        label: "\(activeCount)/\(totalCount)",
                        accessibilityLabel: agentsA11y,
                        palette: palette
                    )
                }
            }
        }
    }

    private func pillContainer<Content: View>(
        palette: AgentFlowPalette,
        @ViewBuilder content: () -> Content
    ) -> some View {
        content()
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .background(Capsule(style: .continuous).fill(palette.lift))
            .overlay(Capsule(style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .shadow(color: Color.black.opacity(colorScheme == .dark ? 0.24 : 0.08), radius: 8, x: 0, y: 2)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("nara-live-activity-pill")
    }

    private func deviceButton(
        iconName: String,
        label: String,
        dot: NaraLiveActivityDot,
        accessibilityLabel: String,
        palette: AgentFlowPalette
    ) -> some View {
        Button(action: onOpenDevices) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                statusDot(dotColor(dot, palette: palette))
                Image(systemName: iconName)
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg)
                Text(verbatim: label)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(accessibilityLabel)
        .accessibilityIdentifier("live-surface-open-chip")
    }

    private func agentsButton(
        label: String,
        accessibilityLabel: String,
        palette: AgentFlowPalette
    ) -> some View {
        Button(action: onOpenAgents) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                statusDot(palette.running)
                Image(systemName: "person.2")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg)
                Text(verbatim: label)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .monospacedDigit()
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(minHeight: AgentFlowComponentSize.composerButton)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(accessibilityLabel)
        .accessibilityIdentifier("nara-live-activity-agents")
    }

    private func statusDot(_ color: Color) -> some View {
        Circle()
            .fill(color)
            .frame(width: 6, height: 6)
            .accessibilityHidden(true)
    }

    private func dotColor(_ dot: NaraLiveActivityDot, palette: AgentFlowPalette) -> Color {
        switch dot {
        case .live: return palette.done
        case .reconnecting: return palette.amb
        case .disconnected: return palette.failed
        }
    }
}

public struct NaraLiveActivityScrollDock: View {
    public static let scrollButtonIdentifier = "nara-scroll-to-bottom-btn"

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let state: NaraLiveActivityState
    private let isScrolledUp: Bool
    private let hasNewResponse: Bool
    private let isKeyboardVisible: Bool
    private let isHiddenByDock: Bool
    private let onOpenDevices: () -> Void
    private let onOpenAgents: () -> Void
    private let onScrollToBottom: () -> Void

    public init(
        state: NaraLiveActivityState,
        isScrolledUp: Bool,
        hasNewResponse: Bool = false,
        isKeyboardVisible: Bool = false,
        isHiddenByDock: Bool = false,
        onOpenDevices: @escaping () -> Void,
        onOpenAgents: @escaping () -> Void,
        onScrollToBottom: @escaping () -> Void
    ) {
        self.state = state
        self.isScrolledUp = isScrolledUp
        self.hasNewResponse = hasNewResponse
        self.isKeyboardVisible = isKeyboardVisible
        self.isHiddenByDock = isHiddenByDock
        self.onOpenDevices = onOpenDevices
        self.onOpenAgents = onOpenAgents
        self.onScrollToBottom = onScrollToBottom
    }

    public static func shouldShowDock(
        state: NaraLiveActivityState,
        isScrolledUp: Bool,
        isKeyboardVisible: Bool,
        isHiddenByDock: Bool
    ) -> Bool {
        if isKeyboardVisible || isHiddenByDock {
            return false
        }
        return state != .hidden || isScrolledUp
    }

    private var effectivePillState: NaraLiveActivityState {
        (isKeyboardVisible || isHiddenByDock) ? .hidden : state
    }

    private var showsScrollButton: Bool {
        isScrolledUp && !isKeyboardVisible && !isHiddenByDock
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let pillState = effectivePillState
        let scrollVisible = showsScrollButton
        let animation: Animation? = reduceMotion ? nil : .easeOut(duration: 0.2)

        ZStack {
            if pillState != .hidden || scrollVisible {
                HStack(spacing: AgentFlowSpace.u2) {
                    if pillState != .hidden {
                        NaraLiveActivityPill(
                            state: pillState,
                            onOpenDevices: onOpenDevices,
                            onOpenAgents: onOpenAgents
                        )
                        .transition(.opacity)
                    }
                    if scrollVisible {
                        Button(action: onScrollToBottom) {
                            HStack(spacing: AgentFlowSpace.u1) {
                                Image(systemName: "chevron.down")
                                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                                    .foregroundStyle(palette.fg)
                                if hasNewResponse {
                                    Text("새 응답")
                                        .font(AgentFlowFont.xxs)
                                        .fontWeight(.medium)
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                }
                            }
                            .padding(.horizontal, hasNewResponse ? AgentFlowSpace.u3 : 0)
                            .frame(
                                minWidth: AgentFlowComponentSize.composerButton,
                                minHeight: AgentFlowComponentSize.composerButton
                            )
                            .background(Capsule().fill(palette.lift))
                            .overlay(Capsule().strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                            .shadow(
                                color: Color.black.opacity(colorScheme == .dark ? 0.24 : 0.08),
                                radius: 8,
                                x: 0,
                                y: 2
                            )
                            .contentShape(Capsule())
                        }
                        .buttonStyle(TactilePillButtonStyle())
                        .accessibilityLabel(hasNewResponse ? "새 응답 · \(NaraCopy.scrollToEnd)" : NaraCopy.scrollToEnd)
                        .accessibilityIdentifier(Self.scrollButtonIdentifier)
                        .transition(
                            .scale(scale: 0.6, anchor: .leading)
                                .combined(with: .move(edge: .leading))
                                .combined(with: .opacity)
                        )
                    }
                }
                .transition(.opacity)
            }
        }
        .frame(maxWidth: .infinity, alignment: .center)
        .allowsHitTesting(pillState != .hidden || scrollVisible)
        .animation(animation, value: scrollVisible)
        .animation(animation, value: hasNewResponse)
        .animation(animation, value: pillState != .hidden)
    }
}

public enum NaraAgentStatus: Equatable, Sendable {
    case queued
    case running
    case completed
    case stopped
    case failed
    case unknown

    public var labelKo: String {
        switch self {
        case .queued: return "대기"
        case .running: return "작업 중"
        case .completed: return "완료"
        case .stopped: return "멈춤"
        case .failed: return "실패"
        case .unknown: return "확인 중"
        }
    }
}

public struct NaraAgentItem: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let status: NaraAgentStatus
    public let statusLabel: String
    public let detail: String?
    public let providerId: String?
    public let providerName: String?
    public let elapsedLabel: String?
    public let branchLabel: String?
    public let canStop: Bool
    public let isStopping: Bool
    public let stopStatusLabel: String?
    public let stopNotice: String?
    public let stopIdentifier: String?

    public init(
        id: String,
        title: String,
        status: NaraAgentStatus,
        statusLabel: String? = nil,
        detail: String? = nil,
        providerId: String? = nil,
        providerName: String? = nil,
        elapsedLabel: String? = nil,
        branchLabel: String? = nil,
        canStop: Bool = false,
        isStopping: Bool = false,
        stopStatusLabel: String? = nil,
        stopNotice: String? = nil,
        stopIdentifier: String? = nil
    ) {
        self.id = id
        self.title = title
        self.status = status
        self.statusLabel = statusLabel ?? status.labelKo
        self.detail = detail
        self.providerId = providerId
        self.providerName = providerName
        self.elapsedLabel = elapsedLabel
        self.branchLabel = branchLabel
        self.canStop = canStop && status == .running
        self.isStopping = isStopping
        self.stopStatusLabel = stopStatusLabel
        self.stopNotice = stopNotice
        self.stopIdentifier = stopIdentifier
    }
}

public struct NaraAgentsSheet<Banner: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let items: [NaraAgentItem]
    private let initialSelectedItemId: String?
    private let onClose: () -> Void
    private let onStop: ((NaraAgentItem) -> Void)?
    private let banner: Banner
    @State private var selectedItemId: String?

    public init(
        items: [NaraAgentItem],
        initialSelectedItemId: String? = nil,
        onClose: @escaping () -> Void,
        onStop: ((NaraAgentItem) -> Void)? = nil,
        @ViewBuilder banner: () -> Banner
    ) {
        self.items = items
        self.initialSelectedItemId = initialSelectedItemId
        self.onClose = onClose
        self.onStop = onStop
        self.banner = banner()
        let resolvedInitial = initialSelectedItemId.flatMap { targetId in
            items.contains(where: { $0.id == targetId }) ? targetId : nil
        }
        _selectedItemId = State(initialValue: resolvedInitial)
    }

    public var runningCount: Int {
        items.filter { $0.status == .running }.count
    }

    private var headerTitle: String {
        if selectedItem != nil {
            return "작업 중인 에이전트 상세"
        }
        return "작업 중인 에이전트 · \(runningCount)"
    }

    private var selectedItem: NaraAgentItem? {
        guard let selectedItemId else { return nil }
        return items.first { $0.id == selectedItemId }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: headerTitle,
            onClose: onClose,
            showsHeader: false,
            header: {
                NaraHead(
                    title: headerTitle,
                    leading: selectedItem == nil ? nil : NaraHeadAction(
                        id: "nara-agents-back",
                        systemImage: "chevron.left",
                        label: NaraCopy.backAction,
                        action: { selectedItemId = nil }
                    ),
                    actions: [
                        NaraHeadAction(
                            id: "nara-sheet-close",
                            systemImage: "xmark",
                            label: NaraCopy.closeAction,
                            action: onClose
                        )
                    ]
                )
            }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if let item = selectedItem {
                    detailBody(item, palette: palette)
                } else {
                    banner
                    if items.isEmpty {
                        NaraNote(message: "작업 중인 에이전트가 없어요.", tone: .neutral)
                            .accessibilityIdentifier("nara-agents-empty")
                    } else {
                        VStack(spacing: AgentFlowSpace.u2) {
                            ForEach(items) { item in
                                agentRow(item, palette: palette)
                            }
                        }
                    }
                }
            }
            .padding(.top, AgentFlowSpace.u2)
        }
        .onChange(of: initialSelectedItemId) { _, nextTarget in
            if let nextTarget, items.contains(where: { $0.id == nextTarget }) {
                selectedItemId = nextTarget
            } else if nextTarget == nil {
                selectedItemId = nil
            }
        }
        .onChange(of: items) { _, nextItems in
            if let selectedItemId, !nextItems.contains(where: { $0.id == selectedItemId }) {
                self.selectedItemId = nil
            } else if selectedItemId == nil,
                      let initialSelectedItemId,
                      nextItems.contains(where: { $0.id == initialSelectedItemId }) {
                self.selectedItemId = initialSelectedItemId
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-agents-sheet")
    }

    private func agentRow(_ item: NaraAgentItem, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2_5) {
                Button {
                    selectedItemId = item.id
                } label: {
                    HStack(alignment: .top, spacing: AgentFlowSpace.u2_5) {
                        Circle()
                            .fill(statusColor(item.status, palette: palette))
                            .frame(width: 8, height: 8)
                            .padding(.top, AgentFlowSpace.u1_5)
                            .accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text(verbatim: item.title)
                                .font(AgentFlowFont.ui.weight(.medium))
                                .foregroundStyle(palette.fg)
                                .lineLimit(3)
                                .multilineTextAlignment(.leading)
                            metadataLine(item, palette: palette)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("nara-agent-row-\(item.id)")

                if item.canStop, let onStop {
                    Button {
                        onStop(item)
                    } label: {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                            .foregroundStyle(palette.fg)
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .background(Circle().fill(palette.s3))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(item.title) 멈추기")
                    .accessibilityIdentifier(item.stopIdentifier ?? "nara-agent-stop-\(item.id)")
                } else if item.isStopping {
                    ProgressView()
                        .controlSize(.small)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                }

                Button {
                    selectedItemId = item.id
                } label: {
                    Image(systemName: "chevron.right")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.composerButton)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(item.title) 상세 보기")
            }

            if let stopStatusLabel = item.stopStatusLabel, !stopStatusLabel.isEmpty {
                StatusPill(text: stopStatusLabel, tone: .needs)
            }
            if let stopNotice = item.stopNotice, !stopNotice.isEmpty {
                Text(verbatim: stopNotice)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.hov))
    }

    private func metadataLine(_ item: NaraAgentItem, palette: AgentFlowPalette) -> some View {
        let segments = [item.statusLabel, item.elapsedLabel].compactMap { $0 }.filter { !$0.isEmpty }
        return HStack(spacing: AgentFlowSpace.u1_5) {
            if !segments.isEmpty {
                Text(verbatim: segments.joined(separator: " · "))
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
            }
            if let providerId = item.providerId, !providerId.isEmpty {
                ProviderBrandBadge(
                    providerId: providerId,
                    displayName: item.providerName ?? providerId,
                    size: 14,
                    showTile: false
                )
            }
            if let branch = item.branchLabel, !branch.isEmpty {
                Text(verbatim: branch)
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }

    private func detailBody(_ item: NaraAgentItem, palette: AgentFlowPalette) -> some View {
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let botState: BotCharacterState = {
            switch item.status {
            case .running: return .working
            case .failed: return .blocked
            case .stopped: return .paused
            case .queued, .completed, .unknown: return .idle
            }
        }()
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack(spacing: AgentFlowSpace.u2_5) {
                BotCharacterView(
                    seed: item.id,
                    state: botState,
                    size: AgentFlowComponentSize.avatarMd,
                    groundColor: palette.sheetBg
                )
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(verbatim: item.title)
                        .font(AgentFlowFont.title)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        Text(verbatim: item.statusLabel)
                            .font(AgentFlowFont.xxs.weight(.medium))
                            .foregroundStyle(statusColor(item.status, palette: palette))
                        if let elapsed = item.elapsedLabel, !elapsed.isEmpty {
                            Text(verbatim: "· \(elapsed)")
                                .font(AgentFlowFont.xxs.monospacedDigit())
                                .foregroundStyle(palette.fg3)
                        }
                    }
                }
                Spacer(minLength: AgentFlowSpace.u2)
                if item.canStop, let onStop {
                    Button {
                        onStop(item)
                    } label: {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.failed))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(item.title) 중지")
                    .accessibilityIdentifier(item.stopIdentifier ?? "nara-agent-detail-stop-\(item.id)")
                } else if item.isStopping {
                    ProgressView()
                        .controlSize(.small)
                        .frame(width: AgentFlowComponentSize.composerButton, height: AgentFlowComponentSize.composerButton)
                }
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if let providerName = item.providerName ?? item.providerId, !providerName.isEmpty {
                    detailRow(label: "프로바이더", value: providerName, palette: palette)
                }
                if let branch = item.branchLabel, !branch.isEmpty {
                    detailRow(label: "작업 ID", value: branch, palette: palette)
                }
                if let detail = item.detail, !detail.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("라이브 로그")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        Text(verbatim: detail)
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(palette.hov))

            if let stopStatusLabel = item.stopStatusLabel, !stopStatusLabel.isEmpty {
                StatusPill(text: stopStatusLabel, tone: .needs)
            }
            if let stopNotice = item.stopNotice, !stopNotice.isEmpty {
                Text(verbatim: stopNotice)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("nara-agent-detail")
    }

    private func detailRow(label: String, value: String, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
            Text(verbatim: label)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .frame(width: 76, alignment: .leading)
            Text(verbatim: value)
                .font(AgentFlowFont.xxs.weight(.medium))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
    }

    private func statusColor(_ status: NaraAgentStatus, palette: AgentFlowPalette) -> Color {
        switch status {
        case .running: return palette.running
        case .completed: return palette.done
        case .stopped, .queued: return palette.needs
        case .failed: return palette.failed
        case .unknown: return palette.idle
        }
    }
}

public extension NaraAgentsSheet where Banner == EmptyView {
    init(
        items: [NaraAgentItem],
        onClose: @escaping () -> Void,
        onStop: ((NaraAgentItem) -> Void)? = nil
    ) {
        self.init(items: items, onClose: onClose, onStop: onStop) { EmptyView() }
    }
}
