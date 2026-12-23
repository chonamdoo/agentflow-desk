import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct AppUpdateNoticeBanner: View {
    @Environment(\.colorScheme) private var colorScheme
    let version: String
    let action: () -> Void

    public init(version: String, action: @escaping () -> Void) {
        self.version = version
        self.action = action
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        Button(action: action) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                Image(systemName: "arrow.down.to.line")
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                    .frame(width: AgentFlowSpace.u5, height: AgentFlowSpace.u5)
                    .accessibilityHidden(true)
                Text("새 버전 \(version)")
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    .lineLimit(1)
                Spacer(minLength: AgentFlowSpace.u2)
                Image(systemName: "chevron.right")
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    .frame(width: AgentFlowSpace.u5, height: AgentFlowSpace.u5)
                    .accessibilityHidden(true)
            }
            .foregroundStyle(palette.tileFg)
            .padding(.horizontal, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .fill(palette.tileBg)
            )
            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityLabel("새 버전 \(version) 업데이트 확인")
        .accessibilityIdentifier("home-app-update-notice")
    }
}

public struct AppUpdateView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    let store: AppUpdateStore
    let isOnline: Bool
    let onDismissAfterDefer: (() -> Void)?

    public init(
        store: AppUpdateStore,
        isOnline: Bool = true,
        onDismissAfterDefer: (() -> Void)? = nil
    ) {
        self.store = store
        self.isOnline = isOnline
        self.onDismissAfterDefer = onDismissAfterDefer
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u5) {
                AppUpdateCardView(
                    state: state,
                    onToggleReleaseNotes: { store.send(.toggleReleaseNotes) },
                    onOpenGuide: { store.send(.presentGuide) },
                    onToggleDefer: {
                        let wasDeferred = state.isDeferredForAvailableVersion
                        store.send(.toggleDeferCurrentVersion)
                        if !wasDeferred {
                            if let onDismissAfterDefer {
                                onDismissAfterDefer()
                            } else {
                                dismiss()
                            }
                        }
                    },
                    onCheckForUpdates: {
                        store.send(.check(isOnline: isOnline))
                    }
                )

                AppUpdateAlertToggleCard(
                    alertsEnabled: state.alertsEnabled,
                    onToggle: {
                        store.send(.setAlertsEnabled(!state.alertsEnabled))
                    }
                )
            }
            .padding(.horizontal, AgentFlowSpace.u5)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("앱 업데이트")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .sheet(
            isPresented: Binding(
                get: { store.state.guideSheetPresented },
                set: { next in
                    if !next {
                        store.send(.dismissGuide)
                    }
                }
            )
        ) {
            if let snapshot = store.state.availableSnapshot {
                AppUpdateGuideSheet(
                    channel: state.installed.channel,
                    targetVersion: snapshot.latestVersion,
                    storeAvailability: snapshot.storeAvailability,
                    onClose: { store.send(.dismissGuide) }
                )
                .presentationDetents([.medium, .large])
                .presentationDragIndicator(.hidden)
                .presentationCornerRadius(28)
            }
        }
    }
}

public struct AppUpdateCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: AppUpdateState
    let onToggleReleaseNotes: () -> Void
    let onOpenGuide: () -> Void
    let onToggleDefer: () -> Void
    let onCheckForUpdates: () -> Void

    public init(
        state: AppUpdateState,
        onToggleReleaseNotes: @escaping () -> Void,
        onOpenGuide: @escaping () -> Void,
        onToggleDefer: @escaping () -> Void,
        onCheckForUpdates: @escaping () -> Void
    ) {
        self.state = state
        self.onToggleReleaseNotes = onToggleReleaseNotes
        self.onOpenGuide = onOpenGuide
        self.onToggleDefer = onToggleDefer
        self.onCheckForUpdates = onCheckForUpdates
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let soft = palette.fg3.opacity(0.14)
        let shape = RoundedRectangle(cornerRadius: AgentFlowSpace.u5, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                Text("AgentFlow · iOS")
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                Text(channelStatusLabel)
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .medium))
                    .foregroundStyle(palette.fg2)
                    .accessibilityIdentifier("app-update-channel-badge")
            }

            HStack(alignment: .center, spacing: AgentFlowSpace.u4) {
                ZStack {
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .fill(isProblemPhase ? soft : palette.tileBg)
                        .frame(width: 46, height: 46)
                    if case .checking = state.phase {
                        ProgressView()
                            .controlSize(.small)
                            .tint(palette.tileFg)
                    } else {
                        Image(systemName: statusIconName)
                            .font(.system(size: AgentFlowLegacyTypeSize.v18, weight: .semibold))
                            .foregroundStyle(isProblemPhase ? palette.fg : palette.tileFg)
                    }
                }
                .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(headlineText)
                        .font(.system(size: AgentFlowLegacyTypeSize.v18, weight: .bold))
                        .foregroundStyle(palette.fg)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("app-update-headline")

                    HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                        Text("현재 \(state.installed.version)")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular).monospacedDigit())
                            .foregroundStyle(palette.fg2)
                            .accessibilityIdentifier("app-update-current-version")
                        if let snapshot = state.availableSnapshot {
                            Text("→")
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                                .foregroundStyle(palette.fg2)
                            Text(snapshot.latestVersion)
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .bold).monospacedDigit())
                                .foregroundStyle(palette.tileFg)
                                .accessibilityIdentifier("app-update-latest-version")
                        }
                    }
                }
            }

            Text(copyText)
                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                .lineSpacing(5)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)

            if let snapshot = state.availableSnapshot,
               let partialLabel = snapshot.storeAvailability.badgeLabelKo {
                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                    Image(systemName: "info.circle")
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                        .foregroundStyle(palette.fg2)
                        .padding(.top, AgentFlowSpace.u1)
                    Text("\(partialLabel) · \(snapshot.storeAvailability.guidanceNoteKo)")
                        .font(.system(size: AgentFlowLegacyTypeSize.v12_5, weight: .medium))
                        .lineSpacing(4)
                        .foregroundStyle(palette.fg2)
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        .fill(soft)
                )
                .accessibilityIdentifier("app-update-partial-availability")
            }

            if case .error = state.phase, let lastSuccess = state.lastSuccessfulCheck {
                Text("마지막 성공 확인: \(lastSuccess.latestVersion) (이번 확인 실패와 별도)")
                    .font(.system(size: AgentFlowLegacyTypeSize.v12_5, weight: .medium).monospacedDigit())
                    .foregroundStyle(palette.fg3)
                    .accessibilityIdentifier("app-update-last-success")
            }

            if let snapshot = state.availableSnapshot {
                VStack(alignment: .leading, spacing: 0) {
                    Rectangle().fill(palette.line2).frame(height: 1)
                    Button(action: onToggleReleaseNotes) {
                        HStack(alignment: .center, spacing: AgentFlowSpace.u2) {
                            Text("변경 내용")
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: AgentFlowSpace.u2)
                            Image(systemName: "chevron.right")
                                .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                                .foregroundStyle(palette.fg2)
                                .rotationEffect(.degrees(state.releaseNotesExpanded ? 90 : 0))
                        }
                        .padding(.trailing, AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, minHeight: 46, alignment: .leading)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("app-update-notes-toggle")
                    Rectangle().fill(palette.line2).frame(height: 1)

                    if state.releaseNotesExpanded {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            let notes = snapshot.releaseNotes.isEmpty
                                ? ["상세 변경 내용이 아직 제공되지 않았어요."]
                                : snapshot.releaseNotes
                            ForEach(Array(notes.enumerated()), id: \.offset) { _, line in
                                HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                    Text("•")
                                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                                        .foregroundStyle(palette.fg2)
                                    Text(line)
                                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                                        .lineSpacing(4)
                                        .foregroundStyle(palette.fg2)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                        .padding(.top, AgentFlowSpace.u3)
                        .padding(.leading, AgentFlowSpace.u2)
                        .accessibilityIdentifier("app-update-notes-list")
                    }
                }
            }

            VStack(spacing: AgentFlowSpace.u2) {
                switch state.phase {
                case .available:
                    Button(action: onOpenGuide) {
                        Text(state.installed.channel.guideButtonTitle)
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u4)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                    .fill(palette.action)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                    }
                    .buttonStyle(TactileCardButtonStyle())
                    .accessibilityIdentifier("app-update-guide-button")

                    Button(action: onToggleDefer) {
                        Text(state.isDeferredForAvailableVersion ? "알림 숨기기 취소" : "나중에")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                            .foregroundStyle(palette.fg2)
                            .padding(.horizontal, AgentFlowSpace.u4)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("app-update-defer-button")

                    if state.isDeferredForAvailableVersion {
                        Text("이 버전의 알림을 숨겼어요. 더 새로운 버전이 나오면 다시 알려요.")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                            .foregroundStyle(palette.fg2)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .accessibilityIdentifier("app-update-deferred-note")
                    }

                case .checking:
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView()
                            .controlSize(.small)
                        Text("확인 중…")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .medium))
                            .foregroundStyle(palette.fg2)
                    }
                    .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                    .accessibilityIdentifier("app-update-checking-status")

                case .current:
                    Button(action: onCheckForUpdates) {
                        Text("업데이트 확인")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u4)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                    .fill(palette.action)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                    }
                    .buttonStyle(TactileCardButtonStyle())
                    .accessibilityIdentifier("app-update-check-button")

                case .error:
                    Button(action: onCheckForUpdates) {
                        Text("다시 시도")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u4)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                    .fill(palette.action)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                    }
                    .buttonStyle(TactileCardButtonStyle())
                    .accessibilityIdentifier("app-update-retry-button")

                case .idle:
                    Button(action: onCheckForUpdates) {
                        Text("업데이트 확인")
                            .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                            .foregroundStyle(palette.actionInk)
                            .padding(.horizontal, AgentFlowSpace.u4)
                            .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                                    .fill(palette.action)
                            )
                            .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                    }
                    .buttonStyle(TactileCardButtonStyle())
                    .accessibilityIdentifier("app-update-check-button")
                }
            }
        }
        .padding(AgentFlowSpace.u5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("app-update-card")
    }

    private var channelStatusLabel: String {
        if let snapshot = state.availableSnapshot,
           let partial = snapshot.storeAvailability.badgeLabelKo {
            return "\(state.installed.channel.displayName) · \(partial)"
        }
        if case .error(.unconfiguredFeed) = state.phase {
            return "\(state.installed.channel.displayName) · 미확인"
        }
        return state.installed.channel.displayName
    }

    private var isProblemPhase: Bool {
        if case .error = state.phase {
            return true
        }
        return false
    }

    private var statusIconName: String {
        switch state.phase {
        case .current:
            return "checkmark"
        case .error:
            return "exclamationmark.triangle"
        case .available, .idle, .checking:
            return "arrow.down.to.line"
        }
    }

    private var headlineText: String {
        switch state.phase {
        case .checking:
            return "새 버전을 확인하고 있어요"
        case .error(let failure):
            return failure.headlineKo
        case .current:
            return "최신 버전입니다"
        case .available:
            return "새 버전이 있습니다"
        case .idle:
            return "설치된 앱 버전"
        }
    }

    private var copyText: String {
        switch state.phase {
        case .checking:
            return "잠시만 기다려 주세요."
        case .error(let failure):
            return failure.detailKo
        case .current:
            return "방금 확인했어요."
        case .available(let snapshot):
            return snapshot.summary.isEmpty
                ? "이 기기의 배포 경로에서 새 버전을 확인할 수 있어요."
                : snapshot.summary
        case .idle:
            return "설치된 빌드(\(state.installed.displayVersion)) 기준으로 공식 배포 정보를 확인합니다."
        }
    }
}

public struct AppUpdateAlertToggleCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let alertsEnabled: Bool
    let onToggle: () -> Void

    public init(alertsEnabled: Bool, onToggle: @escaping () -> Void) {
        self.alertsEnabled = alertsEnabled
        self.onToggle = onToggle
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowSpace.u5, style: .continuous)

        Button(action: onToggle) {
            HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .fill(palette.tileBg)
                    .frame(width: 34, height: 34)
                    .overlay {
                        Image(systemName: "clock")
                            .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                            .foregroundStyle(palette.tileFg)
                    }
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("새 버전 알림")
                        .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                        .foregroundStyle(palette.fg)
                    Text("홈에서 새 버전을 알려 드려요.")
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .regular))
                        .foregroundStyle(palette.fg2)
                }

                Spacer(minLength: AgentFlowSpace.u2)

                Text(alertsEnabled ? "켬" : "끔")
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                    .foregroundStyle(alertsEnabled ? palette.tileFg : palette.fg2)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .padding(.vertical, AgentFlowSpace.u1)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowSpace.u2, style: .continuous)
                            .fill(alertsEnabled ? palette.tileBg : palette.s2)
                    )
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, minHeight: 68, alignment: .leading)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            .contentShape(shape)
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityLabel("새 버전 알림")
        .accessibilityValue(alertsEnabled ? "켬" : "끔")
        .accessibilityIdentifier("app-update-alerts-toggle")
    }
}

public struct AppUpdateGuideSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let channel: AppDistributionChannel
    let targetVersion: String
    let storeAvailability: StoreAvailabilityStatus
    let onClose: () -> Void

    public init(
        channel: AppDistributionChannel,
        targetVersion: String,
        storeAvailability: StoreAvailabilityStatus = .unverified,
        onClose: @escaping () -> Void
    ) {
        self.channel = channel
        self.targetVersion = targetVersion
        self.storeAvailability = storeAvailability
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        VStack(alignment: .leading, spacing: 0) {
            Capsule(style: .continuous)
                .fill(palette.fg4)
                .frame(width: 38, height: AgentFlowSpace.u1)
                .frame(maxWidth: .infinity)
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u3)

            HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                Text(channel.sheetTitle)
                    .font(.system(size: AgentFlowTypeSize.h2, weight: .bold))
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: AgentFlowSpace.u2)
                Button(action: onClose) {
                    Circle()
                        .fill(palette.s2)
                        .frame(width: 44, height: 44)
                        .overlay {
                            Image(systemName: "xmark")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                                .foregroundStyle(palette.fg)
                        }
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Circle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel("닫기")
                .accessibilityIdentifier("app-update-guide-close")
            }
            .padding(.bottom, AgentFlowSpace.u3)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    Text("\(channel.displayName) · \(targetVersion)")
                        .font(.system(size: AgentFlowTypeSize.ui, weight: .bold).monospacedDigit())
                        .foregroundStyle(palette.fg)

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        ForEach(Array(channel.guideSteps.enumerated()), id: \.offset) { index, step in
                            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                Text("\(index + 1).")
                                    .font(.system(size: AgentFlowTypeSize.ui, weight: .medium).monospacedDigit())
                                    .foregroundStyle(palette.fg2)
                                Text(step)
                                    .font(.system(size: AgentFlowTypeSize.ui, weight: .regular))
                                    .lineSpacing(4)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }

                    Rectangle()
                        .fill(palette.line2)
                        .frame(height: 1)

                    Text(storeAvailability.guidanceNoteKo)
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                        .lineSpacing(4)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.top, AgentFlowSpace.u3)
                .padding(.bottom, AgentFlowSpace.u5)
            }

            Button(action: onClose) {
                Text("확인")
                    .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                    .foregroundStyle(palette.actionInk)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.action)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("app-update-guide-confirm")
            .padding(.bottom, AgentFlowSpace.u4)
        }
        .padding(.horizontal, AgentFlowSpace.u5)
        .background(palette.s1.ignoresSafeArea())
    }
}

public struct DeviceUpdateMenuSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let installed: InstalledAppIdentity
    let availableVersion: String?
    let activeHostLabel: String?
    let isConnected: Bool
    let needsAttention: Bool
    let onOpenUpdates: () -> Void
    let onOpenPair: () -> Void
    let onOpenSettings: () -> Void
    let onOpenConnections: (() -> Void)?
    let onClose: () -> Void

    public init(
        installed: InstalledAppIdentity,
        availableVersion: String?,
        activeHostLabel: String?,
        isConnected: Bool,
        needsAttention: Bool = false,
        onOpenUpdates: @escaping () -> Void,
        onOpenPair: @escaping () -> Void,
        onOpenSettings: @escaping () -> Void,
        onOpenConnections: (() -> Void)? = nil,
        onClose: @escaping () -> Void
    ) {
        self.installed = installed
        self.availableVersion = availableVersion
        self.activeHostLabel = activeHostLabel
        self.isConnected = isConnected
        self.needsAttention = needsAttention
        self.onOpenUpdates = onOpenUpdates
        self.onOpenPair = onOpenPair
        self.onOpenSettings = onOpenSettings
        self.onOpenConnections = onOpenConnections
        self.onClose = onClose
    }

    static func connectionDetail(isConnected: Bool, needsAttention: Bool) -> String {
        guard isConnected else { return "오프라인 · QR 또는 연결 주소로 Desk를 연결하세요." }
        return needsAttention
            ? "연결 확인 필요 · 기기 설정에서 상태를 확인하거나 다시 연결하세요."
            : "연결됨 · 기기 설정이나 다시 연결을 열 수 있어요."
    }

    public var body: some View {
        ScrollView {
            menuContent
        }
        .scrollBounceBehavior(.basedOnSize)
        .background(AgentFlowPalette.resolved(for: colorScheme).s1.ignoresSafeArea())
    }

    private var menuContent: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rowShape = RoundedRectangle(cornerRadius: AgentFlowSpace.u5, style: .continuous)

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            Capsule(style: .continuous)
                .fill(palette.fg4)
                .frame(width: 38, height: AgentFlowSpace.u1)
                .frame(maxWidth: .infinity)
                .padding(.top, AgentFlowSpace.u2)

            HStack(alignment: .center) {
                Text("기기 · 업데이트")
                    .font(.system(size: AgentFlowTypeSize.h2, weight: .bold))
                    .foregroundStyle(palette.fg)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: AgentFlowSpace.u2)
                Button(action: onClose) {
                    Circle()
                        .fill(palette.s2)
                        .frame(width: 44, height: 44)
                        .overlay {
                            Image(systemName: "xmark")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                                .foregroundStyle(palette.fg)
                        }
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Circle())
                }
                .buttonStyle(TactilePillButtonStyle())
                .accessibilityLabel("닫기")
            }

            Button(action: onOpenUpdates) {
                HStack(alignment: .center, spacing: AgentFlowSpace.u3) {
                    RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                        .fill(palette.tileBg)
                        .frame(width: 36, height: 36)
                        .overlay {
                            Image(systemName: "square.stack.3d.up")
                                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                                .foregroundStyle(palette.tileFg)
                        }
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("앱 업데이트")
                            .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                            .foregroundStyle(palette.fg)
                        Text(
                            availableVersion.map { "새 버전 \($0) · 현재 v\(installed.version)" }
                                ?? "이 휴대폰에 설치한 버전 확인 · v\(installed.version)"
                        )
                        .font(.system(size: AgentFlowTypeSize.xxs, weight: .regular))
                        .foregroundStyle(palette.fg2)
                    }
                    Spacer(minLength: AgentFlowSpace.u2)
                    Image(systemName: "chevron.right")
                        .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, minHeight: 68, alignment: .leading)
                .background(rowShape.fill(palette.s2))
                .overlay(rowShape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                .contentShape(rowShape)
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("device-menu-app-updates")

            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text(activeHostLabel ?? "연결된 Desk 없음")
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .semibold))
                    .foregroundStyle(palette.fg2)
                Text(Self.connectionDetail(isConnected: isConnected, needsAttention: needsAttention))
                    .font(.system(size: AgentFlowLegacyTypeSize.v14, weight: .regular))
                    .foregroundStyle(palette.fg2)
            }

            Button(action: isConnected ? onOpenSettings : onOpenPair) {
                Text(isConnected ? "기기 · 업데이트 설정" : "기기 연결")
                    .font(.system(size: AgentFlowTypeSize.ui, weight: .semibold))
                    .foregroundStyle(palette.actionInk)
                    .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u8)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.action)
                    )
                    .contentShape(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("device-menu-connection-action")

            if isConnected, let onOpenConnections {
                Button("연결 · 채널 관리", action: onOpenConnections)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("device-menu-connections")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u5)
        .padding(.bottom, AgentFlowSpace.u4)
    }
}
