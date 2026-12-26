import AgentFlowDomain
import Observation
import SwiftUI

public enum NaraPartKind: String, CaseIterable, Sendable, Equatable {
    case shell
    case head
    case dock
    case sheet
    case msg
    case input
    case ask
    case run
    case flow
    case out
    case note
    case row
    case view
    case sift
    case sent
    case hist
    case num
    case cal
    case pick
    case form
    case stop
}

public enum NaraCopy {
    public static let appName = "Nara"
    public static let connectionExpired = "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요."
    public static let reconnect = "다시 연결"
    public static let offline = "연결이 끊겼어요. 읽던 내용은 그대로 남아 있어요."
    public static let phoneLockNotice = "나머지는 컴퓨터에서 바꿀 수 있어요."
    public static let confirmFallback = "확인"
    public static let cancelFallback = "취소"
    public static let moreAction = "더 보기"
    public static let collapseAction = "접기"
    public static let closeAction = "닫기"
    public static let backAction = "뒤로"
    public static let retryAction = "다시 시도"
    public static let quoteAction = "골라서 말하기"
    public static let insertAction = "넣기"
    public static let noValue = "아직 값이 없어요"
    public static let loadFailed = "값을 불러오지 못했어요"
    public static let stopAllConfirmTitle = "모두 멈출까요?"
    public static let stopAllConfirmDetail = "진행 중인 모든 작업과 예약을 멈춰요."
    public static let stopAllAction = "모두 멈추기"
}

public enum NaraShellDepth {
    public static let maxPhoneDepth = 3

    public static func isAllowed(_ depth: Int) -> Bool {
        depth >= 0 && depth <= maxPhoneDepth
    }
}

public enum NaraPhoneLock {
    private static let lockedSections: [String: Set<String>] = [
        "acct1": ["켜기", "이름", "순서", "로그인과 한도", "로그아웃", "API 키", "로그인 명령", "계정 삭제"],
        "conn": ["다시 연결"],
        "connr": ["다시 연결", "테스트", "커넥터 넣기"],
        "dev": ["모든 기기", "기기 연결하기", "다른 Mac"],
        "dev1": ["이름", "할 수 있는 것", "볼 프로젝트", "개인 비서"],
        "me": ["켜기", "메일 보내기", "모두 끊기"],
        "pjset": ["계정", "권한"],
        "keys": ["바꾸기", "삭제"],
        "acct": ["계정 추가"],
        "tools": ["다시 점검", "설치 명령"]
    ]

    private static let fullyLockedScreens: Set<String> = [
        "acctown", "ac_key", "ac_del", "mdef", "key_add", "watch",
        "sk_try", "sk_zip", "b_in", "b_pack", "cn_1", "ch_key",
        "ch_pair", "ch_tk", "ch_in", "mcp_ls", "mcpin", "pr_edit",
        "pr_sync", "mc_wr", "hook", "tl_cmd", "pair", "me_ac",
        "me_web", "acctadd", "net"
    ]

    public static func isLocked(screen: String, actionLabel: String) -> Bool {
        if fullyLockedScreens.contains(screen) {
            return true
        }
        guard let labels = lockedSections[screen] else {
            return false
        }
        return labels.contains { actionLabel.hasPrefix($0) }
    }
}

public enum NaraSheetPresentation: Identifiable, Equatable, Sendable {
    case sheet(id: String)
    case overlay(id: String)

    public var id: String {
        switch self {
        case .sheet(let id): return "sheet:\(id)"
        case .overlay(let id): return "overlay:\(id)"
        }
    }
}

public struct NaraAlertModel: Identifiable, Equatable, Sendable {
    public let id: String
    public let title: String
    public let message: String
    public let primaryLabel: String
    public let secondaryLabel: String?
    public let isDestructive: Bool

    public init(
        id: String,
        title: String,
        message: String,
        primaryLabel: String,
        secondaryLabel: String? = nil,
        isDestructive: Bool = false
    ) {
        self.id = id
        self.title = title
        self.message = message
        self.primaryLabel = primaryLabel
        self.secondaryLabel = secondaryLabel
        self.isDestructive = isDestructive
    }

    public var buttonCount: Int {
        secondaryLabel == nil ? 1 : 2
    }
}

@MainActor
@Observable
public final class NaraSheetCoordinator {
    public private(set) var activeSheetId: String?
    public private(set) var activeAlert: NaraAlertModel?
    public private(set) var overlayStack: [String] = []
    public private(set) var rejectedNestedSheetCount = 0

    public init() {}

    public var hasActiveSheet: Bool {
        activeSheetId != nil
    }

    public var topOverlayId: String? {
        overlayStack.last
    }

    @discardableResult
    public func presentSheet(id: String) -> Bool {
        guard activeSheetId == nil else {
            rejectedNestedSheetCount += 1
            return false
        }
        activeSheetId = id
        return true
    }

    public func dismissSheet(id: String? = nil) {
        guard let activeSheetId else { return }
        if let id, activeSheetId != id { return }
        self.activeSheetId = nil
        activeAlert = nil
    }

    @discardableResult
    public func presentAlert(_ alert: NaraAlertModel) -> Bool {
        guard activeAlert == nil else {
            return false
        }
        activeAlert = alert
        return true
    }

    public func dismissAlert() {
        activeAlert = nil
    }

    public func pushOverlay(id: String) {
        if overlayStack.last == id { return }
        overlayStack.append(id)
    }

    public func popOverlay(id: String? = nil) {
        guard let top = overlayStack.last else { return }
        if let id, top != id { return }
        overlayStack.removeLast()
    }

    public func reset() {
        activeSheetId = nil
        activeAlert = nil
        overlayStack.removeAll()
    }
}

public struct NaraShell<TopBanner: View, Content: View, BottomBar: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let topBanner: TopBanner
    private let content: Content
    private let bottomBar: BottomBar

    public init(
        @ViewBuilder topBanner: () -> TopBanner,
        @ViewBuilder content: () -> Content,
        @ViewBuilder bottomBar: () -> BottomBar
    ) {
        self.topBanner = topBanner()
        self.content = content()
        self.bottomBar = bottomBar()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            topBanner
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            bottomBar
        }
        .background(palette.bg.ignoresSafeArea())
    }
}

public struct NaraHeadAction: Identifiable {
    public let id: String
    public let systemImage: String
    public let label: String
    public let action: () -> Void

    public init(
        id: String,
        systemImage: String,
        label: String,
        action: @escaping () -> Void
    ) {
        self.id = id
        self.systemImage = systemImage
        self.label = label
        self.action = action
    }
}

public struct NaraHead: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let isLoading: Bool
    private let leading: NaraHeadAction?
    private let actions: [NaraHeadAction]
    private let overflowActions: [NaraHeadAction]

    public init(
        title: String,
        isLoading: Bool = false,
        leading: NaraHeadAction? = nil,
        actions: [NaraHeadAction] = [],
        overflowActions: [NaraHeadAction] = []
    ) {
        self.title = title
        self.isLoading = isLoading
        self.leading = leading
        self.actions = Array(actions.prefix(3))
        self.overflowActions = Array(actions.dropFirst(3)) + overflowActions
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            if let leading {
                iconButton(leading, palette: palette)
            }
            if isLoading {
                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                    .fill(palette.s2)
                    .frame(maxWidth: AgentFlowComponentSize.controlLg * 3, minHeight: AgentFlowSpace.u5)
                    .accessibilityLabel(title)
            } else {
                Text(title)
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .accessibilityAddTraits(.isHeader)
            }
            Spacer(minLength: AgentFlowSpace.u1)
            ForEach(actions) { item in
                iconButton(item, palette: palette)
            }
            if !overflowActions.isEmpty {
                Menu {
                    ForEach(overflowActions) { item in
                        Button(action: item.action) {
                            Label(item.label, systemImage: item.systemImage)
                        }
                    }
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(NaraCopy.moreAction)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .frame(minHeight: AgentFlowComponentSize.controlLg)
        .background(palette.bg)
    }

    private func iconButton(_ item: NaraHeadAction, palette: AgentFlowPalette) -> some View {
        Button(action: item.action) {
            Image(systemName: item.systemImage)
                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .medium))
                .foregroundStyle(palette.fg)
                .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                .contentShape(Rectangle())
        }
        .buttonStyle(TactilePillButtonStyle())
        .accessibilityLabel(item.label)
        .accessibilityIdentifier(item.id)
    }
}

public struct NaraDock<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let isPresented: Bool
    private let onClose: () -> Void
    private let content: Content

    public init(
        title: String,
        isPresented: Bool,
        onClose: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.isPresented = isPresented
        self.onClose = onClose
        self.content = content()
    }

    public var body: some View {
        if isPresented {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            let shape = UnevenRoundedRectangle(
                topLeadingRadius: AgentFlowRadius.xl2,
                topTrailingRadius: AgentFlowRadius.xl2
            )
            VStack(spacing: 0) {
                NaraHead(
                    title: title,
                    actions: [
                        NaraHeadAction(
                            id: "nara-dock-close",
                            systemImage: "xmark",
                            label: NaraCopy.closeAction,
                            action: onClose
                        )
                    ]
                )
                ScrollView {
                    content
                        .padding(.horizontal, AgentFlowSpace.u4)
                        .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
                }
            }
            .frame(maxWidth: .infinity)
            .background(shape.fill(palette.s1))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
    }
}

public struct NaraSheet<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let onClose: () -> Void
    private let footerTitle: String?
    private let isFooterDisabled: Bool
    private let onFooterAction: (() -> Void)?
    private let content: Content

    public init(
        title: String,
        onClose: @escaping () -> Void,
        footerTitle: String? = nil,
        isFooterDisabled: Bool = false,
        onFooterAction: (() -> Void)? = nil,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.onClose = onClose
        self.footerTitle = footerTitle
        self.isFooterDisabled = isFooterDisabled
        self.onFooterAction = onFooterAction
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            Capsule(style: .continuous)
                .fill(palette.line2)
                .frame(width: AgentFlowSpace.u7, height: AgentFlowSpace.u1)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityHidden(true)
            NaraHead(
                title: title,
                actions: [
                    NaraHeadAction(
                        id: "nara-sheet-close",
                        systemImage: "xmark",
                        label: NaraCopy.closeAction,
                        action: onClose
                    )
                ]
            )
            ScrollView {
                content
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.bottom, AgentFlowSpace.u4)
            }
            if let footerTitle, let onFooterAction {
                Button(footerTitle, action: onFooterAction)
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(isFooterDisabled)
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.bottom, AgentFlowSpace.u4)
            }
        }
        .background(palette.s1.ignoresSafeArea())
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.hidden)
    }
}

public struct NaraAlert: View {
    @Environment(\.colorScheme) private var colorScheme
    private let model: NaraAlertModel
    private let onPrimary: () -> Void
    private let onSecondary: (() -> Void)?

    public init(
        model: NaraAlertModel,
        onPrimary: @escaping () -> Void,
        onSecondary: (() -> Void)? = nil
    ) {
        self.model = model
        self.onPrimary = onPrimary
        self.onSecondary = onSecondary
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text(model.title)
                .font(AgentFlowFont.title)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            Text(model.message)
                .font(AgentFlowFont.body)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: AgentFlowSpace.u2) {
                if let secondaryLabel = model.secondaryLabel {
                    Button(secondaryLabel) {
                        onSecondary?()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                }
                if model.isDestructive {
                    Button(model.primaryLabel, action: onPrimary)
                        .buttonStyle(DangerButtonStyle())
                } else {
                    Button(model.primaryLabel, action: onPrimary)
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(shape.fill(palette.s1))
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }
}

public struct NaraOverlay<Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let onDismiss: () -> Void
    private let content: Content

    public init(
        title: String,
        onDismiss: @escaping () -> Void,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.onDismiss = onDismiss
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(spacing: 0) {
            NaraHead(
                title: title,
                leading: NaraHeadAction(
                    id: "nara-overlay-back",
                    systemImage: "chevron.left",
                    label: NaraCopy.backAction,
                    action: onDismiss
                )
            )
            content
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .background(palette.bg.ignoresSafeArea())
    }
}

public enum NaraRowState: Sendable, Equatable {
    case normal
    case waiting
    case selected
    case focused
    case done
    case failed
}

public struct NaraRow<Leading: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let subtitle: String?
    private let trailingText: String?
    private let state: NaraRowState
    private let badgeCount: Int
    private let action: (() -> Void)?
    private let leading: Leading

    public init(
        title: String,
        subtitle: String? = nil,
        trailingText: String? = nil,
        state: NaraRowState = .normal,
        badgeCount: Int = 0,
        action: (() -> Void)? = nil,
        @ViewBuilder leading: () -> Leading
    ) {
        self.title = title
        self.subtitle = subtitle
        self.trailingText = trailingText
        self.state = state
        self.badgeCount = badgeCount
        self.action = action
        self.leading = leading()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let rowContent = HStack(spacing: AgentFlowSpace.u3) {
            leading
                .frame(minWidth: AgentFlowComponentSize.avatarSm, minHeight: AgentFlowComponentSize.avatarSm)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(title)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(titleColor(palette))
                    .lineLimit(1)
                    .truncationMode(.tail)
                if let subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
            Spacer(minLength: AgentFlowSpace.u2)
            if badgeCount > 0 {
                Text(badgeCount > 99 ? "99+" : "\(badgeCount)")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.actionInk)
                    .padding(.horizontal, AgentFlowSpace.u1_5)
                    .padding(.vertical, AgentFlowSpace.u0_5)
                    .background(Capsule(style: .continuous).fill(palette.needs))
            } else if let trailingText, !trailingText.isEmpty {
                Text(trailingText)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(state == .failed ? palette.failed : palette.fg3)
                    .lineLimit(1)
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(backgroundColor(palette))
        )
        .overlay {
            if state == .focused {
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .strokeBorder(palette.fg3, lineWidth: AgentFlowBorder.focus)
            }
        }
        .contentShape(Rectangle())

        if let action {
            Button(action: action) {
                rowContent
            }
            .buttonStyle(.plain)
        } else {
            rowContent
        }
    }

    private func backgroundColor(_ palette: AgentFlowPalette) -> Color {
        switch state {
        case .selected: return palette.sel
        case .focused: return palette.hov
        case .normal, .waiting, .done, .failed: return .clear
        }
    }

    private func titleColor(_ palette: AgentFlowPalette) -> Color {
        switch state {
        case .selected, .focused: return palette.fg
        case .waiting: return palette.fg2
        case .done: return palette.fg3
        case .failed: return palette.failed
        case .normal: return palette.fg2
        }
    }
}

public enum NaraNoteTone: Sendable, Equatable {
    case neutral
    case failed
    case offline
}

public struct NaraNote: View {
    @Environment(\.colorScheme) private var colorScheme
    private let message: String
    private let reason: String?
    private let tone: NaraNoteTone
    private let actionTitle: String?
    private let actionIdentifier: String?
    private let onAction: (() -> Void)?

    public init(
        message: String,
        reason: String? = nil,
        tone: NaraNoteTone = .neutral,
        actionTitle: String? = nil,
        actionIdentifier: String? = nil,
        onAction: (() -> Void)? = nil
    ) {
        self.message = message
        self.reason = reason
        self.tone = tone
        self.actionTitle = actionTitle
        self.actionIdentifier = actionIdentifier
        self.onAction = onAction
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
        let iconName = tone == .failed ? "exclamationmark.triangle" : "info.circle"
        let iconColor = tone == .failed ? palette.failed : palette.fg3
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: iconName)
                .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                .foregroundStyle(iconColor)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(message)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                if let reason, !reason.isEmpty {
                    Text(reason)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: AgentFlowSpace.u1)
            if let actionTitle, let onAction {
                let button = Button(action: onAction) {
                    Text(actionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactilePillButtonStyle())
                if let actionIdentifier {
                    button.accessibilityIdentifier(actionIdentifier)
                } else {
                    button
                }
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
        .background(shape.fill(palette.hov))
    }
}

public enum NaraStopScope: Sendable, Equatable {
    case reply(label: String)
    case task(label: String)
    case all(label: String)

    public var requiresConfirmation: Bool {
        if case .all = self { return true }
        return false
    }

    public var buttonLabel: String {
        switch self {
        case .reply(let label), .task(let label), .all(let label):
            return label
        }
    }
}

public struct NaraStop: View {
    @Environment(\.colorScheme) private var colorScheme
    private let scope: NaraStopScope
    private let isStopping: Bool
    private let summary: String?
    private let onStop: () -> Void
    @State private var confirmingAll = false

    public init(
        scope: NaraStopScope,
        isStopping: Bool = false,
        summary: String? = nil,
        onStop: @escaping () -> Void
    ) {
        self.scope = scope
        self.isStopping = isStopping
        self.summary = summary
        self.onStop = onStop
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            Button {
                if scope.requiresConfirmation {
                    confirmingAll = true
                } else {
                    onStop()
                }
            } label: {
                HStack(spacing: AgentFlowSpace.u2) {
                    if isStopping {
                        ProgressView()
                            .controlSize(.small)
                            .tint(palette.stopFg)
                    } else {
                        Image(systemName: "stop.fill")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                    }
                    Text(scope.buttonLabel)
                        .font(AgentFlowFont.ui.weight(.semibold))
                }
                .foregroundStyle(palette.stopFg)
                .padding(.horizontal, AgentFlowSpace.u4)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .fill(palette.stopBg)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                        .strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline)
                )
                .contentShape(Rectangle())
            }
            .buttonStyle(TactilePillButtonStyle())
            .disabled(isStopping)
            .alert(NaraCopy.stopAllConfirmTitle, isPresented: $confirmingAll) {
                Button(NaraCopy.cancelFallback, role: .cancel) {}
                Button(NaraCopy.stopAllAction, role: .destructive, action: onStop)
            } message: {
                Text(NaraCopy.stopAllConfirmDetail)
            }
            if let summary, !summary.isEmpty {
                Text(summary)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
