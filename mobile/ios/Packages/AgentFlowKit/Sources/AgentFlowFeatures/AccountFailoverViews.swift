import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import SwiftUI

struct AccountFailoverBodyObserver: Sendable, Equatable {
    let id: UUID
    let onEvaluate: @Sendable (String) -> Void
    init(id: UUID = UUID(), onEvaluate: @escaping @Sendable (String) -> Void) { self.id = id; self.onEvaluate = onEvaluate }
    static func == (lhs: Self, rhs: Self) -> Bool { lhs.id == rhs.id }
}

private struct AccountFailoverBodyObserverKey: EnvironmentKey { static let defaultValue: AccountFailoverBodyObserver? = nil }
extension EnvironmentValues {
    var accountFailoverBodyObserver: AccountFailoverBodyObserver? {
        get { self[AccountFailoverBodyObserverKey.self] }
        set { self[AccountFailoverBodyObserverKey.self] = newValue }
    }
}

struct AccountFailoverSettingsContainer: View {
    let store: AccountFailoverStore
    var hostName: String? = nil
    var canEditWorkspace: Bool = false
    var managementHost: RemoteHostProfile? = nil
    @State private var management: AccountManagementModel?
    var body: some View {
        let allowSwitch = canEditWorkspace && store.state.settingsSlice.allowConversationAccountSwitch
        AccountFailoverSectionView(
            state: store.state.settingsSlice,
            hostName: hostName,
            canSwitchConversationAccount: allowSwitch,
            onSelectConversationAccount: allowSwitch
                ? { account in
                    store.send(.selectConversationAccount(provider: account.provider, accountId: account.id))
                }
                : nil,
            onRetryLoad: { store.send(.load) },
            management: management,
            canManageAccounts: canEditWorkspace
                && management?.isAccessRevoked == false
                && store.state.settingsSlice.allowAccountManagement
        )
        .task { store.send(.load) }
        .task(id: managementHost) {
            management?.close()
            management = managementHost.map { host in
                AccountManagementModel(
                    repository: LiveAccountManagementRepository(
                        apiClient: Container.shared.apiClient(),
                        profileStore: Container.shared.remoteProfileStore(),
                        host: host
                    ),
                    onChanged: { store.send(.load) }
                )
            }
        }
    }
}

struct AccountFailoverSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    let state: AccountFailoverSettingsSlice
    var hostName: String? = nil
    var canSwitchConversationAccount: Bool = false
    var onSelectConversationAccount: ((ProviderAccountItem) -> Void)? = nil
    let onRetryLoad: () -> Void
    var management: AccountManagementModel? = nil
    var canManageAccounts: Bool = false

    @State private var route: AccountManagementRoute?
    @State private var pendingRoute: AccountManagementRoute?
    @State private var selectedAccount: ProviderAccountItem?
    @State private var openedAccountSheetId: String?
    @State private var showTroubleshoot = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let displayHost = (hostName?.isEmpty == false ? hostName! : "연결된 컴퓨터")
        let effectiveSwitchEnabled = canSwitchConversationAccount && onSelectConversationAccount != nil
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AccountFailoverHeaderView(
                title: FailoverNoticeCopy.sectionTitle,
                noticeTitle: "\(displayHost) · \(canManageAccounts ? "계정 관리 허용됨" : effectiveSwitchEnabled ? "새 대화 계정 선택 허용됨" : "조회 전용")",
                noticeBody: canManageAccounts ? AccountLoginCopy.managementBody : FailoverNoticeCopy.hostManagedBody,
                onTroubleshoot: {
                    if NaraSheetSlotHelper.acquire(id: "account-troubleshoot", coordinator: sheetCoordinator) {
                        showTroubleshoot = true
                    }
                }
            )
            .equatable()
            .id("account-failover-header")
            if state.isLoading && state.slices.allSatisfy({ $0.allAccounts.isEmpty }) {
                Text("연결된 컴퓨터의 계정 목록을 불러오는 중입니다.").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            if state.isProviderListMissing {
                Text(ProviderDirectory.missingListNotice).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("accounts-provider-list-missing")
            }
            if let errorMessage = state.errorMessage {
                NaraNote(
                    message: "연결 계정 정보를 불러오지 못했습니다",
                    reason: errorMessage,
                    tone: .failed,
                    actionTitle: "다시 확인",
                    actionIdentifier: "accounts-retry",
                    onAction: onRetryLoad
                )
            }
            if let actionError = management?.actionError, route == nil {
                NaraNote(message: actionError, tone: .failed)
                    .accessibilityIdentifier("account-action-error")
            }
            if state.slices.isEmpty && !state.isLoading && state.errorMessage == nil && !state.isProviderListMissing {
                Text("연결된 컴퓨터에 등록된 계정이 없습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("connected-accounts-empty")
            }
            ForEach(state.slices) { slice in
                ProviderConnectedAccountsCardView(
                    slice: slice,
                    multiAccountLoginAvailable: state.multiAccountLoginAvailable,
                    selectedAccountId: state.selectedNewChatAccounts[slice.provider],
                    canManageAccounts: canManageAccounts,
                    onAddAccount: {
                        present(.add(
                            provider: slice.provider,
                            providerName: slice.providerName,
                            existingNames: slice.allAccounts.map(\.accountNameCandidate)
                        ))
                    },
                    onSelectAccount: { account in
                        let id = "account-detail-\(account.id)"
                        if NaraSheetSlotHelper.acquire(id: id, coordinator: sheetCoordinator) {
                            openedAccountSheetId = id
                            selectedAccount = account
                        }
                    }
                ).equatable()
            }
        }
        .sheet(
            item: $selectedAccount,
            onDismiss: {
                if let openedAccountSheetId {
                    NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
                }
                openedAccountSheetId = nil
                if let next = pendingRoute {
                    pendingRoute = nil
                    present(next)
                }
            }
        ) { account in
            ConnectedAccountDetailSheet(
                account: account,
                hostName: displayHost,
                billingDetail: state.slices.first { $0.provider == account.provider }?.billingInactiveDetail(for: account),
                management: canManageAccounts ? detailActions(for: account) : nil,
                isSelectedForNewChat: state.selectedNewChatAccounts[account.provider] == account.id,
                canSwitch: effectiveSwitchEnabled && account.canStartConversation,
                onSelect: {
                    onSelectConversationAccount?(account)
                    if let openedAccountSheetId {
                        NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
                    }
                    openedAccountSheetId = nil
                    selectedAccount = nil
                },
                onRecheck: {
                    onRetryLoad()
                    if let openedAccountSheetId {
                        NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
                    }
                    openedAccountSheetId = nil
                    selectedAccount = nil
                },
                onDismiss: {
                    if let openedAccountSheetId {
                        NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
                    }
                    openedAccountSheetId = nil
                    selectedAccount = nil
                }
            )
            .onDisappear {
                if let openedAccountSheetId {
                    NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
                }
            }
        }
        .sheet(
            isPresented: $showTroubleshoot,
            onDismiss: { NaraSheetSlotHelper.release(id: "account-troubleshoot", coordinator: sheetCoordinator) }
        ) {
            ConnectedAccountsTroubleshootSheet(
                slices: state.slices,
                onRecheck: {
                    onRetryLoad()
                    NaraSheetSlotHelper.release(id: "account-troubleshoot", coordinator: sheetCoordinator)
                    showTroubleshoot = false
                },
                onDismiss: {
                    NaraSheetSlotHelper.release(id: "account-troubleshoot", coordinator: sheetCoordinator)
                    showTroubleshoot = false
                }
            )
        }
        .sheet(
            item: $route,
            onDismiss: {
                management?.close()
                NaraSheetSlotHelper.release(id: Self.manageSheetId, coordinator: sheetCoordinator)
            }
        ) { next in
            if let management {
                AccountManagementSheet(route: next, model: management, onClose: { route = nil })
                    .presentationDetents([.large])
            }
        }
        .onChange(of: canManageAccounts ? management.map(ObjectIdentifier.init) : nil) { _, _ in
            pendingRoute = nil
            route = nil
        }
        .onDisappear {
            NaraSheetSlotHelper.release(id: Self.manageSheetId, coordinator: sheetCoordinator)
            NaraSheetSlotHelper.release(id: "account-troubleshoot", coordinator: sheetCoordinator)
            if let openedAccountSheetId {
                NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
            }
            openedAccountSheetId = nil
        }
    }

    private static let manageSheetId = "account-manage"

    private func present(_ next: AccountManagementRoute) {
        if NaraSheetSlotHelper.acquire(id: Self.manageSheetId, coordinator: sheetCoordinator) {
            route = next
        }
    }

    private func closeDetail() {
        if let openedAccountSheetId {
            NaraSheetSlotHelper.release(id: openedAccountSheetId, coordinator: sheetCoordinator)
        }
        openedAccountSheetId = nil
        selectedAccount = nil
    }

    private func detailActions(for account: ProviderAccountItem) -> ConnectedAccountActions? {
        guard let management, AccountManagementPolicy.canManage(account),
              let slice = state.slices.first(where: { $0.provider == account.provider }) else { return nil }
        let accounts = slice.allAccounts
        let title = "\(account.providerName) · \(account.displayLabel)"
        let open: (AccountManagementRoute) -> Void = { next in
            pendingRoute = next
            closeDetail()
        }
        let run: (@escaping () async -> Void) -> Void = { operation in
            closeDetail()
            Task { await operation() }
        }
        func mover(_ offset: Int) -> (() -> Void)? {
            guard AccountManagementPolicy.reordered(accounts, moving: account.id, by: offset) != nil else { return nil }
            return { run { await management.move(accounts, accountId: account.id, by: offset) } }
        }
        return ConnectedAccountActions(
            onLogIn: AccountManagementPolicy.canLogIn(account, capabilities: slice.capabilities)
                ? { open(.login(accountId: account.id, title: title)) }
                : nil,
            onMoveUp: mover(-1),
            onMoveDown: mover(1),
            onProbe: { run { await management.probe(accountId: account.id) } },
            onLogOut: AccountManagementPolicy.canLogOut(account, capabilities: slice.capabilities)
                ? { open(.logOut(accountId: account.id, title: title)) }
                : nil,
            onDelete: { open(.delete(accountId: account.id, title: title)) }
        )
    }
}

struct ConnectedAccountActions {
    let onLogIn: (() -> Void)?
    let onMoveUp: (() -> Void)?
    let onMoveDown: (() -> Void)?
    let onProbe: () -> Void
    let onLogOut: (() -> Void)?
    let onDelete: () -> Void
}

struct AccountFailoverHeaderView: View, Equatable {
    let title, noticeTitle, noticeBody: String
    let onTroubleshoot: () -> Void
    @Environment(\.accountFailoverBodyObserver) private var bodyObserver
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.title == rhs.title && lhs.noticeTitle == rhs.noticeTitle && lhs.noticeBody == rhs.noticeBody
    }
    var body: some View {
        let _ = bodyObserver?.onEvaluate("header")
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                SectionHeading(text: title)
                Spacer(minLength: 0)
                Button("연결 문제 확인", action: onTroubleshoot)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .fixedSize()
                    .layoutPriority(1)
                    .accessibilityIdentifier("mobile-troubleshoot-btn")
            }
            InlineNotice(tone: .idle, icon: "info.circle", title: noticeTitle, detail: noticeBody)
        }
    }
}

private struct ProviderConnectedAccountsCardView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accountFailoverBodyObserver) private var bodyObserver
    let slice: ProviderFailoverSlice
    let multiAccountLoginAvailable: Bool
    let selectedAccountId: String?
    let canManageAccounts: Bool
    let onAddAccount: () -> Void
    let onSelectAccount: (ProviderAccountItem) -> Void
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
            && lhs.multiAccountLoginAvailable == rhs.multiAccountLoginAvailable
            && lhs.selectedAccountId == rhs.selectedAccountId
            && lhs.canManageAccounts == rhs.canManageAccounts
    }

    private func quotaSummaryLine(for account: ProviderAccountItem) -> String {
        if account.isApiKeyBilling {
            return "API 키 과금 · 구독 한도와 별도"
        }
        if !account.quotaWindows.isEmpty {
            return account.quotaWindows.map { win in
                "\(win.label) \(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: win.remainingPercent, isLimited: win.isLimited))"
            }.joined(separator: " · ")
        }
        return FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: account.remainingPercent, isLimited: account.isLimited)
    }

    var body: some View {
        let _ = bodyObserver?.onEvaluate("provider:\(slice.provider.wire)")
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let accounts = slice.allAccounts
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                ProviderBrandBadge(
                    providerId: slice.provider.wire,
                    displayName: slice.providerName,
                    size: 22,
                    showTile: false
                )
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text("\(slice.providerName) (\(accounts.count))")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(!slice.usesLogin
                        ? "로그인 계정이 필요 없는 로컬 CLI"
                        : (canManageAccounts ? "이 휴대폰에서 로그인·계정 관리" : "호스트 연결 안내 · 모바일에서 등록/로그아웃 불가"))
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 0)
                if slice.hasReportedCapabilities {
                    let multiUnlocked = slice.usesLogin && multiAccountLoginAvailable && slice.capabilities.supportsMultiAccount
                    StatusPill(
                        text: !slice.usesLogin ? "로그인 불필요" : (multiUnlocked ? "다중 계정 지원" : "단일 로그인"),
                        tone: multiUnlocked ? .done : .idle
                    )
                    .fixedSize()
                    .layoutPriority(1)
                }
            }
            if let err = slice.errorMessage { Text(err).font(AgentFlowFont.xxs).foregroundStyle(palette.failed) }
            if slice.hasNoUsableAccount { NoUsableAccountNote(slice: slice) }
            Rectangle().fill(palette.line).frame(height: 1)
            if !slice.usesLogin {
                NaraUnavailableFeatureRow(
                    title: "자동 전환",
                    reason: "로그인 계정을 쓰지 않는 로컬 CLI는 구독 한도 자동 전환을 지원하지 않아요.",
                    systemImage: "arrow.triangle.2.circlepath"
                )
                .accessibilityIdentifier("connected-account-autorotate-unavailable-\(slice.provider.wire)")
            } else if let policy = slice.rotationPolicy {
                OwnerAutoRotateStatusView(providerWire: slice.provider.wire, policy: policy)
                Rectangle().fill(palette.line).frame(height: 1)
            }
            if accounts.isEmpty {
                if slice.usesLogin {
                    Text("연결된 컴퓨터에 등록된 계정이 없습니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("connected-accounts-empty")
                }
            } else {
                Text(OwnerAutoRotateCopy.accountsTitle(isOn: slice.ownerAutoRotate))
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                    .accessibilityAddTraits(.isHeader)
                ForEach(accounts) { account in
                    let recovery = AccountRecoveryClassifier.classify(account)
                    let billingDetail = slice.billingInactiveDetail(for: account)
                    let subtitle = billingDetail ?? recovery?.title ?? quotaSummaryLine(for: account)
                    let primaryWindow = account.quotaWindows.first
                    let barPercent = primaryWindow?.remainingPercent ?? account.remainingPercent
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                HStack(spacing: AgentFlowSpace.u1) {
                                    Text(account.displayLabel)
                                        .font(AgentFlowFont.ui.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .lineLimit(1)
                                        .fixedSize(horizontal: false, vertical: true)
                                    if selectedAccountId == account.id {
                                        StatusPill(text: "새 대화 선택됨", tone: .done)
                                            .fixedSize()
                                            .layoutPriority(1)
                                    }
                                    if billingDetail != nil {
                                        StatusPill(text: OwnerAutoRotateCopy.billingBadge, tone: .idle)
                                            .fixedSize()
                                            .layoutPriority(1)
                                    }
                                }
                                Text(subtitle)
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(billingDetail == nil && (account.isLimited || recovery != nil) ? palette.failed : palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            Spacer(minLength: 0)
                            Button("상세") { onSelectAccount(account) }
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .fixedSize()
                                .layoutPriority(1)
                                .accessibilityIdentifier("connected-account-detail-\(account.provider.wire)-\(account.id)")
                        }
                        if !account.isApiKeyBilling, let barPercent {
                            NaraUsageLimitBar(
                                label: account.displayLabel,
                                remainingPercent: barPercent,
                                timeRemainingFraction: nil
                            )
                        }
                    }
                    .frame(minHeight: 44)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("connected-account-\(account.provider.wire)-\(account.id)")
                }
                if slice.rotationPolicy != nil {
                    AccountCaption(text: accounts.count < 2 ? OwnerAutoRotateCopy.singleAccount : OwnerAutoRotateCopy.sameProviderOnly)
                }
            }
            if canManageAccounts,
               AccountManagementPolicy.canAddAccount(slice, multiAccountLoginAvailable: multiAccountLoginAvailable) {
                Button("계정 추가", action: onAddAccount)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .accessibilityIdentifier("connected-account-add-\(slice.provider.wire)")
            } else if !slice.usesLogin {
                NaraUnavailableFeatureRow(
                    title: "계정 추가",
                    reason: ProviderDirectory.noLoginNotice,
                    systemImage: "person.badge.plus"
                )
                .accessibilityIdentifier("connected-account-add-unavailable-\(slice.provider.wire)")
            } else if canManageAccounts,
                      slice.hasReportedCapabilities {
                let addUnavailableReason = (!accounts.isEmpty && !(multiAccountLoginAvailable && slice.capabilities.supportsMultiAccount))
                    ? "단일 로그인만 지원해 추가 계정을 등록할 수 없어요."
                    : "이 제공자는 모바일 계정 추가를 지원하지 않아요."
                NaraUnavailableFeatureRow(
                    title: "계정 추가",
                    reason: addUnavailableReason,
                    systemImage: "person.badge.plus"
                )
                .accessibilityIdentifier("connected-account-add-unavailable-\(slice.provider.wire)")
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("connected-accounts-card-\(slice.provider.wire)")
    }
}

private struct ConnectedAccountDetailSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let account: ProviderAccountItem
    let hostName: String
    let billingDetail: String?
    let management: ConnectedAccountActions?
    let isSelectedForNewChat: Bool
    let canSwitch: Bool
    let onSelect, onRecheck, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let recovery = AccountRecoveryClassifier.classify(account)
        NaraSheet(
            title: "계정 상세",
            onClose: onDismiss,
            footerTitle: canSwitch ? (isSelectedForNewChat ? "새 대화 계정 선택됨" : "이번 새 대화에 선택") : "다시 확인",
            onFooterAction: canSwitch ? onSelect : onRecheck
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("\(account.providerName) · \(account.displayLabel)")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                if account.isApiKeyBilling {
                    Text("API 키 과금 방식 · 구독 사용량 한도와 분리되어 집계됩니다.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                } else if !account.quotaWindows.isEmpty {
                    ForEach(account.quotaWindows) { win in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text("\(win.label): \(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: win.remainingPercent, isLimited: win.isLimited))")
                                .font(AgentFlowFont.body)
                                .foregroundStyle((win.isLimited || win.remainingPercent == 0) ? palette.failed : palette.fg2)
                            if let reset = win.resetsAt, !reset.isEmpty {
                                resetLine(reset, palette: palette)
                            }
                        }
                    }
                } else {
                    Text(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: account.remainingPercent, isLimited: account.isLimited))
                        .font(AgentFlowFont.body)
                        .foregroundStyle((account.isLimited || account.remainingPercent == 0) ? palette.failed : palette.fg2)
                    if let reset = account.resetsAt, !reset.isEmpty {
                        resetLine(reset, palette: palette)
                    }
                }
                if let usageChecked = account.usageCheckedAt, !usageChecked.isEmpty {
                    let label = HostResourcesFormatter.parseSampledAt(usageChecked).map { "\(BoardCard.clock($0))에 잼" } ?? usageChecked
                    Text(label).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                if let authChecked = account.lastCheckedAt, !authChecked.isEmpty {
                    let label = HostResourcesFormatter.parseSampledAt(authChecked).map { "인증 확인 · \(BoardCard.clock($0))에 잼" } ?? "인증 확인 · \(authChecked)"
                    Text(label).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                if let billingDetail {
                    NaraNote(message: OwnerAutoRotateCopy.billingBadge, reason: billingDetail)
                }
                if let recovery {
                    NaraNote(message: recovery.title, reason: recovery.detail, tone: .failed)
                }
                if let management {
                    managementButtons(management)
                }
                Text(management == nil
                    ? "\(hostName)의 설정 → 프로바이더와 계정에서 공식 로그인, 별칭 변경, 로그아웃 및 프로젝트 기본값을 관리합니다. 모바일에는 CLI 자격 증명을 전송하지 않습니다."
                    : "별칭과 프로젝트 기본값은 \(hostName)에서 바꿉니다. 로그인 정보는 휴대폰에 저장하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.top, AgentFlowSpace.u3)
        }
        .accessibilityIdentifier(canSwitch ? "mobile-pick-conversation-account" : "connected-account-detail-sheet")
    }

    private func managementButtons(_ actions: ConnectedAccountActions) -> some View {
        HStack(spacing: AgentFlowSpace.u2) {
            if let onLogIn = actions.onLogIn {
                Button("이 휴대폰에서 로그인", action: onLogIn)
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("account-manage-login")
            }
            Menu {
                if let onMoveUp = actions.onMoveUp { Button("순서 위로", action: onMoveUp) }
                if let onMoveDown = actions.onMoveDown { Button("순서 아래로", action: onMoveDown) }
                Button("상태 확인", action: actions.onProbe)
                if let onLogOut = actions.onLogOut { Button("로그아웃", action: onLogOut) }
                Button("삭제", role: .destructive, action: actions.onDelete)
            } label: {
                Text("더 보기")
                    .font(AgentFlowFont.ui)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .contentShape(Rectangle())
            }
            .accessibilityIdentifier("account-manage-more")
        }
    }

    @ViewBuilder
    private func resetLine(_ raw: String, palette: AgentFlowPalette) -> some View {
        if let reset = HostResourcesFormatter.parseSampledAt(raw) {
            ResetCountdown(reset) { label, _ in
                Text(label ?? "").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
        }
    }
}

private struct ConnectedAccountsTroubleshootSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let slices: [ProviderFailoverSlice]
    let onRecheck, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let issues: [(ProviderAccountItem, AccountRecoveryBanner)] = slices.flatMap(\.allAccounts).compactMap { acct in
            AccountRecoveryClassifier.classify(acct).map { (acct, $0) }
        }
        let billing: [(ProviderAccountItem, String)] = slices.flatMap { slice in
            slice.allAccounts.compactMap { account in slice.billingInactiveDetail(for: account).map { (account, $0) } }
        }
        NaraSheet(
            title: "연결 문제 확인",
            onClose: onDismiss,
            footerTitle: "상태 다시 확인",
            onFooterAction: onRecheck
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if issues.isEmpty && billing.isEmpty {
                    Text("현재 확인된 계정 연결 문제가 없습니다. 일시 장애 시에는 화면과 초안을 유지하며 자동 재전송하지 않습니다.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                } else {
                    ForEach(issues, id: \.0.id) { acct, guide in
                        NaraNote(
                            message: "\(acct.providerName) · \(acct.displayLabel): \(guide.title)",
                            reason: guide.detail,
                            tone: .failed
                        )
                    }
                    ForEach(billing, id: \.0.id) { account, detail in
                        NaraNote(
                            message: "\(account.providerName) · \(account.displayLabel): \(OwnerAutoRotateCopy.billingBadge)",
                            reason: detail
                        )
                    }
                }
            }
        }
    }
}

struct AccountFailoverToastHost: View {
    let store: AccountFailoverStore
    let onOpenSettings: () -> Void
    var body: some View {
        if let toast = store.state.activeFailoverToast {
            FailoverToastBannerView(
                event: toast,
                onOpenSettings: { store.send(.dismissFailoverToast); onOpenSettings() },
                onDismiss: { store.send(.dismissFailoverToast) }
            )
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
        }
        if let err = store.state.shellErrorMessage {
            HStack(spacing: AgentFlowSpace.u2) {
                InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: "계정 상태를 확인하지 못했습니다", detail: err)
                Button(FailoverNoticeCopy.dismissLabel) { store.send(.dismissShellError) }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("failover-shell-error-dismiss")
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
        }
    }
}

struct AccountFailoverLimitSheetHost: View {
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    let store: AccountFailoverStore
    let onOpenSettings: () -> Void
    @State private var ownedLimitSheetId: String?

    @MainActor
    static func syncPending(
        activeNoticeId: String?,
        coordinator: NaraSheetCoordinator?,
        ownedLimitSheetId: inout String?
    ) {
        guard let activeNoticeId else {
            if let owned = ownedLimitSheetId {
                NaraSheetSlotHelper.release(id: owned, coordinator: coordinator)
                ownedLimitSheetId = nil
            }
            return
        }
        let sheetId = "account-limit-notice-\(activeNoticeId)"
        if let owned = ownedLimitSheetId, owned != sheetId {
            NaraSheetSlotHelper.release(id: owned, coordinator: coordinator)
            ownedLimitSheetId = nil
        }
        if coordinator?.activeSheetId == sheetId {
            ownedLimitSheetId = sheetId
            return
        }
        guard ownedLimitSheetId != sheetId || coordinator?.activeSheetId == nil else {
            return
        }
        if NaraSheetSlotHelper.acquire(id: sheetId, coordinator: coordinator) {
            ownedLimitSheetId = sheetId
        }
    }

    private var presentedNotice: Binding<ProviderLimitReachedNotice?> {
        Binding(
            get: {
                guard let notice = store.state.activeLimitNotice else { return nil }
                let sheetId = "account-limit-notice-\(notice.id)"
                if let sheetCoordinator {
                    guard sheetCoordinator.activeSheetId == sheetId else { return nil }
                } else {
                    guard ownedLimitSheetId == sheetId else { return nil }
                }
                return notice
            },
            set: { next in
                if next == nil {
                    if let ownedLimitSheetId {
                        NaraSheetSlotHelper.release(id: ownedLimitSheetId, coordinator: sheetCoordinator)
                    }
                    ownedLimitSheetId = nil
                    store.send(.dismissLimitNotice)
                }
            }
        )
    }

    var body: some View {
        Color.clear.frame(width: 0, height: 0)
            .onChange(of: store.state.activeLimitNotice?.id, initial: true) { _, nextId in
                Self.syncPending(
                    activeNoticeId: nextId,
                    coordinator: sheetCoordinator,
                    ownedLimitSheetId: &ownedLimitSheetId
                )
            }
            .onChange(of: sheetCoordinator?.activeSheetId, initial: true) { _, activeId in
                guard activeId == nil else { return }
                Self.syncPending(
                    activeNoticeId: store.state.activeLimitNotice?.id,
                    coordinator: sheetCoordinator,
                    ownedLimitSheetId: &ownedLimitSheetId
                )
            }
            .onDisappear {
                if let ownedLimitSheetId {
                    NaraSheetSlotHelper.release(id: ownedLimitSheetId, coordinator: sheetCoordinator)
                }
                ownedLimitSheetId = nil
            }
            .sheet(item: presentedNotice) { notice in
                let sheetId = "account-limit-notice-\(notice.id)"
                LimitReachedNoticeSheet(
                    notice: notice,
                    ownerAutoRotate: store.state.ownerAutoRotate(for: notice.provider),
                    onOpenSettings: {
                        NaraSheetSlotHelper.release(id: sheetId, coordinator: sheetCoordinator)
                        ownedLimitSheetId = nil
                        store.send(.dismissLimitNotice)
                        onOpenSettings()
                    },
                    onDismiss: {
                        NaraSheetSlotHelper.release(id: sheetId, coordinator: sheetCoordinator)
                        ownedLimitSheetId = nil
                        store.send(.dismissLimitNotice)
                    }
                )
                .id(notice.id)
                .onDisappear {
                    NaraSheetSlotHelper.release(id: sheetId, coordinator: sheetCoordinator)
                    if ownedLimitSheetId == sheetId {
                        ownedLimitSheetId = nil
                    }
                }
            }
    }
}

struct FailoverToastBannerView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let event: ProviderFailoverNotification
    let onOpenSettings, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let providerName = providers.name(for: event.fromProvider)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Text("\(providerName) 계정 상태 안내").font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                if !event.hasDestination { StatusPill(text: "확인 필요", tone: .needs) }
            }
            Text(FailoverTimelineLine(event, providers: providers).text)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            HStack(spacing: AgentFlowSpace.u2) {
                Spacer(minLength: 0)
                Button(FailoverNoticeCopy.openSettingsLabel, action: onOpenSettings).buttonStyle(SurfaceSecondaryButtonStyle())
                Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("account-limit-notice-banner")
    }
}

struct LimitReachedNoticeSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let notice: ProviderLimitReachedNotice
    let ownerAutoRotate: Bool?
    let onOpenSettings, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let providerDisplay = providers.name(for: notice.provider)
        NaraSheet(
            title: "구독 한도 안내",
            onClose: onDismiss,
            footerTitle: FailoverNoticeCopy.openSettingsLabel,
            onFooterAction: onOpenSettings
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("\(providerDisplay) 구독 한도에 도달했습니다")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                Text(FailoverNoticeCopy.limitReachedBody(
                    provider: providerDisplay, resetsAt: notice.resetsAt, ownerAutoRotate: ownerAutoRotate
                ))
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}
