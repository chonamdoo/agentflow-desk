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
    public static let scrollToEnd = "맨 아래로"
    public static let loadingConversation = "이전 대화를 불러오는 중"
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
    private static let lockedEntries: [String: Set<String>] = [
        "c_queue": ["고치기"],
        "pjset": ["계정", "권한", "#AI마다 쓸 계정"],
        "acct1": ["켜기", "이름", "순서", "로그인과 한도", "로그아웃", "보기만 하는", "시작 전에", "이 계정만", "API 키", "로그인 명령", "계정 삭제"],
        "ac_cmd": ["다시 확인"],
        "conv": ["다른 대화에서", "승인한 기억 쓰기"],
        "mem": ["승인한 기억을"],
        "b_skill": ["쓰기", "아니요", "스킬 넣기", "빼기", "파일에서", "검증된", "테스트 문제로"],
        "skill1": ["새 모델로", "스킬 개선"],
        "botadd": ["봇 묶음", "링크나 글로 가져오기"],
        "b_link": ["은행", "메일", "일정", "다른 연결"],
        "conn": ["다시 연결"],
        "connr": ["다시 연결", "테스트", "커넥터 넣기"],
        "chan": ["#켜기", "#다른 메신저", "#지금 상태", "보내 보기", "받기 테스트", "말 걸 수"],
        "ch_hook": ["답을"],
        "mcp": ["목록에서", "직접", "모두 테스트"],
        "dev": ["모든 기기", "기기 연결하기", "다른 Mac"],
        "dev1": ["이름", "할 수 있는 것", "볼 프로젝트", "개인 비서", "내 메일", "내 일정", "내 Slack", "봇이 일정"],
        "askph": ["물어보기"],
        "me": ["켜기", "메일과", "메일 보내기", "내 말투로", "정해진", "다른 서버", "모두 끊기", "다른 메일", "읽어도"],
        "me_dr": ["보내기 요청", "고치기", "다시 쓰기", "초안만"],
        "inc_res": ["테스트 공간"],
        "studio": ["백업 확인"],
        "old_1": ["남은 변경", "폴더 지우기"],
        "keys": ["바꾸기", "삭제"],
        "acct": ["계정 추가"],
        "model": ["직접 호출"],
        "pjrule": ["고치기", "세 도구"],
        "modlist": ["허용한"],
        "safe": ["새 대화", "내가 없을", "가장 높은", "열린 대화"],
        "b_back": ["되돌리기", "지금 백업", "되살린"],
        "tools": ["다시 점검", "설치 명령"]
    ]

    private static let fullyLockedScreens: Set<String> = [
        "acctown", "ac_key", "ac_del", "mdef", "key_add", "watch",
        "sk_try", "sk_zip", "b_in", "b_pack", "cn_1", "conn_im",
        "conn_sl", "conn_w", "ch_key", "ch_pair", "ch_tk", "ch_in",
        "mcp_ls", "mcpin", "pr_edit", "pr_sync", "mc_wr", "hook",
        "tl_cmd", "pair", "me_ac", "me_web", "acctadd", "net"
    ]

    public static func isLocked(screen: String, actionLabel: String, section: String? = nil) -> Bool {
        if fullyLockedScreens.contains(screen) {
            return true
        }
        guard let entries = lockedEntries[screen] else {
            return false
        }
        return entries.contains { entry in
            if entry.hasPrefix("#") {
                return section == String(entry.dropFirst())
            }
            return actionLabel.hasPrefix(entry)
        }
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

    public init(
        id: String,
        title: String,
        message: String,
        primaryLabel: String,
        secondaryLabel: String? = nil
    ) {
        self.id = id
        self.title = title
        self.message = message
        self.primaryLabel = primaryLabel
        self.secondaryLabel = secondaryLabel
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

private struct NaraSheetCoordinatorKey: EnvironmentKey {
    static let defaultValue: NaraSheetCoordinator? = nil
}

public extension EnvironmentValues {
    var naraSheetCoordinator: NaraSheetCoordinator? {
        get { self[NaraSheetCoordinatorKey.self] }
        set { self[NaraSheetCoordinatorKey.self] = newValue }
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
    public let detail: String?
    public let isEnabled: Bool
    public let choices: [NaraHeadAction]
    public let action: () -> Void

    public init(
        id: String,
        systemImage: String,
        label: String,
        detail: String? = nil,
        isEnabled: Bool = true,
        choices: [NaraHeadAction] = [],
        action: @escaping () -> Void = {}
    ) {
        self.id = id
        self.systemImage = systemImage
        self.label = label
        self.detail = detail
        self.isEnabled = isEnabled
        self.choices = choices
        self.action = action
    }
}

public struct NaraHead: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let subtitle: String?
    private let titleActions: [NaraHeadAction]
    private let titleActionLabel: String
    private let isLoading: Bool
    private let leading: NaraHeadAction?
    private let actions: [NaraHeadAction]
    private let overflowActions: [NaraHeadAction]
    private let backgroundColor: Color?

    public init(
        title: String,
        subtitle: String? = nil,
        titleActions: [NaraHeadAction] = [],
        titleActionLabel: String = "",
        isLoading: Bool = false,
        leading: NaraHeadAction? = nil,
        actions: [NaraHeadAction] = [],
        overflowActions: [NaraHeadAction] = [],
        backgroundColor: Color? = nil
    ) {
        self.title = title
        self.subtitle = subtitle
        self.titleActions = titleActions
        self.titleActionLabel = titleActionLabel
        self.isLoading = isLoading
        self.leading = leading
        self.actions = Array(actions.prefix(3))
        self.overflowActions = Array(actions.dropFirst(3)) + overflowActions
        self.backgroundColor = backgroundColor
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
            } else if titleActions.isEmpty {
                titleBlock(palette: palette)
                    .accessibilityElement(children: .combine)
                    .accessibilityAddTraits(.isHeader)
            } else {
                Menu {
                    menuItems(titleActions)
                } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        titleBlock(palette: palette)
                        Image(systemName: "chevron.down")
                            .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .layoutPriority(1)
                .accessibilityLabel("\(titleActionLabel), 지금 \(title)")
                .accessibilityIdentifier("nara-head-title-menu")
            }
            Spacer(minLength: AgentFlowSpace.u1)
            ForEach(actions) { item in
                iconButton(item, palette: palette)
            }
            if !overflowActions.isEmpty {
                Menu {
                    menuItems(overflowActions)
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.system(size: AgentFlowComponentSize.iconMd, weight: .semibold))
                        .foregroundStyle(palette.fg)
                        .frame(width: AgentFlowComponentSize.controlMd, height: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .accessibilityLabel(NaraCopy.moreAction)
                .accessibilityIdentifier("nara-head-overflow")
            }
        }
        .padding(.horizontal, AgentFlowSpace.u2)
        .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
        .background(backgroundColor ?? palette.bg)
    }

    private func titleBlock(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(subtitle == nil ? AgentFlowFont.title : AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .lineLimit(1)
                .truncationMode(.tail)
            if let subtitle {
                Text(subtitle)
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(1)
            }
        }
    }

    private func menuItems(_ items: [NaraHeadAction]) -> some View {
        ForEach(items) { item in
            if item.choices.isEmpty {
                menuButton(item)
            } else {
                Menu {
                    ForEach(item.choices) { menuButton($0) }
                } label: {
                    Label(item.label, systemImage: item.systemImage)
                }
                .accessibilityIdentifier(item.id)
            }
        }
    }

    private func menuButton(_ item: NaraHeadAction) -> some View {
        Button(action: item.action) {
            Label(item.label, systemImage: item.systemImage)
            if let detail = item.detail {
                Text(detail)
            }
        }
        .disabled(!item.isEnabled)
        .accessibilityIdentifier(item.id)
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
        .disabled(!item.isEnabled)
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
            .background(shape.fill(palette.sheetBg))
            .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
        }
    }
}

public struct NaraSheet<Header: View, Content: View>: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let onClose: () -> Void
    private let footerTitle: String?
    private let isFooterDisabled: Bool
    private let onFooterAction: (() -> Void)?
    private let backgroundColor: Color?
    private let showsHeader: Bool
    private let header: Header
    private let content: Content

    public init(
        title: String,
        onClose: @escaping () -> Void,
        footerTitle: String? = nil,
        isFooterDisabled: Bool = false,
        onFooterAction: (() -> Void)? = nil,
        backgroundColor: Color? = nil,
        showsHeader: Bool = true,
        @ViewBuilder header: () -> Header,
        @ViewBuilder content: () -> Content
    ) {
        self.title = title
        self.onClose = onClose
        self.footerTitle = footerTitle
        self.isFooterDisabled = isFooterDisabled
        self.onFooterAction = onFooterAction
        self.backgroundColor = backgroundColor
        self.showsHeader = showsHeader
        self.header = header()
        self.content = content()
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let resolvedBackground = backgroundColor ?? palette.sheetBg
        VStack(spacing: 0) {
            Capsule(style: .continuous)
                .fill(palette.line2)
                .frame(width: AgentFlowSpace.u9, height: AgentFlowSpace.u1)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityHidden(true)
            if showsHeader {
                NaraHead(
                    title: title,
                    actions: [
                        NaraHeadAction(
                            id: "nara-sheet-close",
                            systemImage: "xmark",
                            label: NaraCopy.closeAction,
                            action: onClose
                        )
                    ],
                    backgroundColor: resolvedBackground
                )
            }
            header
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
        .background(resolvedBackground.ignoresSafeArea())
        .presentationCornerRadius(AgentFlowRadius.xl2)
        .presentationDragIndicator(.hidden)
    }
}

public extension NaraSheet where Header == EmptyView {
    init(
        title: String,
        onClose: @escaping () -> Void,
        footerTitle: String? = nil,
        isFooterDisabled: Bool = false,
        onFooterAction: (() -> Void)? = nil,
        backgroundColor: Color? = nil,
        showsHeader: Bool = true,
        @ViewBuilder content: () -> Content
    ) {
        self.init(
            title: title,
            onClose: onClose,
            footerTitle: footerTitle,
            isFooterDisabled: isFooterDisabled,
            onFooterAction: onFooterAction,
            backgroundColor: backgroundColor,
            showsHeader: showsHeader,
            header: { EmptyView() },
            content: content
        )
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
        let content = VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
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
                Button(model.primaryLabel, action: onPrimary)
                    .buttonStyle(AchromaticPrimaryButtonStyle())
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)

        ViewThatFits(in: .vertical) {
            content
            ScrollView(.vertical) {
                content
            }
            .scrollBounceBehavior(.basedOnSize)
            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous))
        }
        .naraDialogSurface(scheme: colorScheme)
    }
}

public extension View {
    func naraDialogSurface(scheme: ColorScheme, cornerRadius: CGFloat = AgentFlowRadius.xl) -> some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let elevation = AgentFlowElevation.lift1
        let isDark = scheme == .dark
        let shadow = ShadowStyle.drop(
            color: elevation.shadowColor(isDark: isDark),
            radius: elevation.shadowRadius(isDark: isDark),
            y: elevation.shadowY()
        )
        return background(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous).fill(palette.sheetBg.shadow(shadow)))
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
    case selectedFocused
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
            if state == .focused || state == .selectedFocused {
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
        case .selected, .selectedFocused: return palette.sel
        case .focused: return palette.hov
        case .normal, .waiting, .done, .failed: return .clear
        }
    }

    private func titleColor(_ palette: AgentFlowPalette) -> Color {
        switch state {
        case .selected, .focused, .selectedFocused, .waiting: return palette.fg
        case .done: return palette.fg4
        case .failed: return palette.failed
        case .normal: return palette.fg2
        }
    }
}

public enum NaraNoteTone: Sendable, Equatable {
    case neutral
    case warning
    case failed
    case offline
}

public struct NaraNote: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.isInsideNaraCard) private var isEmbedded
    private let message: String
    private let reason: String?
    private let tone: NaraNoteTone
    private let systemImage: String?
    private let actionTitle: String?
    private let actionIdentifier: String?
    private let onAction: (() -> Void)?
    private let customAction: AnyView?
    private let onDismiss: (() -> Void)?

    public init(
        message: String,
        reason: String? = nil,
        tone: NaraNoteTone = .neutral,
        systemImage: String? = nil,
        actionTitle: String? = nil,
        actionIdentifier: String? = nil,
        onAction: (() -> Void)? = nil,
        onDismiss: (() -> Void)? = nil
    ) {
        self.message = message
        self.reason = reason
        self.tone = tone
        self.systemImage = systemImage
        self.actionTitle = actionTitle
        self.actionIdentifier = actionIdentifier
        self.onAction = onAction
        self.customAction = nil
        self.onDismiss = onDismiss
    }

    public init<Action: View>(
        message: String,
        reason: String? = nil,
        tone: NaraNoteTone = .neutral,
        systemImage: String? = nil,
        onDismiss: (() -> Void)? = nil,
        @ViewBuilder action: () -> Action
    ) {
        self.message = message
        self.reason = reason
        self.tone = tone
        self.systemImage = systemImage
        self.actionTitle = nil
        self.actionIdentifier = nil
        self.onAction = nil
        self.customAction = AnyView(action())
        self.onDismiss = onDismiss
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        if isEmbedded {
            row(palette: palette)
                .frame(maxWidth: .infinity, minHeight: AgentFlowSpace.u7, alignment: .leading)
        } else if tone == .neutral {
            row(palette: palette)
                .padding(.vertical, AgentFlowSpace.u2)
                .padding(.horizontal, AgentFlowSpace.u1)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
        } else {
            let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
            let borderColor = tone == .warning ? palette.amb.opacity(AgentFlowOpacity.tintBorder) : palette.line
            row(palette: palette)
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd, alignment: .leading)
                .background(shape.fill(palette.s1))
                .overlay(shape.strokeBorder(borderColor, lineWidth: AgentFlowBorder.hairline))
        }
    }

    private func row(palette: AgentFlowPalette) -> some View {
        let isFlat = isEmbedded || tone == .neutral
        let iconSize = isFlat ? AgentFlowComponentSize.iconMd : AgentFlowComponentSize.iconLg
        let gap = isFlat ? AgentFlowSpace.u2 : AgentFlowSpace.u3
        let flatTitleColor: Color = switch tone {
        case .failed: palette.failed
        case .warning: palette.amb
        case .neutral, .offline: palette.fg2
        }
        let iconName = systemImage ?? ((tone == .failed || tone == .warning) ? "exclamationmark.triangle" : "info.circle")
        let iconColor: Color = switch tone {
        case .failed: palette.failed
        case .warning: palette.amb
        case .neutral, .offline: palette.fg3
        }
        return HStack(spacing: AgentFlowSpace.u2) {
            HStack(alignment: .top, spacing: gap) {
                Image(systemName: iconName)
                    .font(.system(size: AgentFlowComponentSize.iconMd, weight: isFlat ? .regular : .semibold))
                    .foregroundStyle(iconColor)
                    .frame(width: iconSize, height: iconSize)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(message)
                        .font(AgentFlowFont.xxs.weight(isFlat ? .medium : .semibold))
                        .foregroundStyle(isFlat ? flatTitleColor : palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    if let reason, !reason.isEmpty {
                        Text(reason)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                Spacer(minLength: 0)
            }
            if let customAction {
                customAction
            } else if let actionTitle, let onAction {
                actionButton(actionTitle, palette: palette, action: onAction)
            }
            if let onDismiss {
                Button(action: onDismiss) {
                    Image(systemName: "xmark")
                        .font(.system(size: AgentFlowComponentSize.iconSm, weight: .semibold))
                        .foregroundStyle(palette.fg3)
                        .frame(width: AgentFlowLayout.controlMinHeight, height: AgentFlowLayout.controlMinHeight)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(NaraCopy.closeAction)
            }
        }
    }

    @ViewBuilder
    private func actionButton(_ title: String, palette: AgentFlowPalette, action: @escaping () -> Void) -> some View {
        let button = Button(title, action: action)
            .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            .fixedSize()
        if let actionIdentifier {
            button.accessibilityIdentifier(actionIdentifier)
        } else {
            button
        }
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
                Button(NaraCopy.stopAllAction, action: onStop)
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

public struct NaraRadioMark: View {
    @Environment(\.colorScheme) private var colorScheme
    private let isSelected: Bool
    private let size: CGFloat

    public init(isSelected: Bool, size: CGFloat = AgentFlowComponentSize.iconLg) {
        self.isSelected = isSelected
        self.size = size
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ZStack {
            if isSelected {
                Circle()
                    .fill(palette.radioSelected)
                Image(systemName: "checkmark")
                    .font(.system(size: max(9, size * 0.52), weight: .bold))
                    .foregroundStyle(palette.bg)
            } else {
                Circle()
                    .strokeBorder(palette.fg4, lineWidth: AgentFlowBorder.badgeCutout)
            }
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

public struct NaraScrollEdgeFadeModifier: ViewModifier {
    private let surface: Color
    private let showsTop: Bool
    private let showsBottom: Bool
    private let topHeight: CGFloat
    private let bottomHeight: CGFloat

    public init(
        surface: Color,
        showsTop: Bool,
        showsBottom: Bool,
        topHeight: CGFloat = AgentFlowSpace.u5,
        bottomHeight: CGFloat = AgentFlowSpace.u7
    ) {
        self.surface = surface
        self.showsTop = showsTop
        self.showsBottom = showsBottom
        self.topHeight = topHeight
        self.bottomHeight = bottomHeight
    }

    public func body(content: Content) -> some View {
        content
            .overlay(alignment: .top) {
                if showsTop {
                    LinearGradient(
                        colors: [surface, surface.opacity(0)],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                    .frame(height: topHeight)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
            .overlay(alignment: .bottom) {
                if showsBottom {
                    LinearGradient(
                        colors: [surface.opacity(0), surface],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                    .frame(height: bottomHeight)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                }
            }
    }
}

public extension View {
    func naraScrollEdgeFade(
        surface: Color,
        showsTop: Bool = true,
        showsBottom: Bool = true,
        topHeight: CGFloat = AgentFlowSpace.u5,
        bottomHeight: CGFloat = AgentFlowSpace.u7
    ) -> some View {
        modifier(
            NaraScrollEdgeFadeModifier(
                surface: surface,
                showsTop: showsTop,
                showsBottom: showsBottom,
                topHeight: topHeight,
                bottomHeight: bottomHeight
            )
        )
    }
}
