import AgentFlowDesignSystem
import AgentFlowDomain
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
            onRetryLoad: { store.send(.load) }
        ).task { store.send(.load) }
    }
}

struct AccountFailoverSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: AccountFailoverSettingsSlice
    var hostName: String? = nil
    var canSwitchConversationAccount: Bool = false
    var onSelectConversationAccount: ((ProviderAccountItem) -> Void)? = nil
    let onRetryLoad: () -> Void

    @State private var selectedAccount: ProviderAccountItem?
    @State private var showTroubleshoot = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let displayHost = (hostName?.isEmpty == false ? hostName! : "연결된 컴퓨터")
        let effectiveSwitchEnabled = canSwitchConversationAccount && onSelectConversationAccount != nil
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AccountFailoverHeaderView(
                title: FailoverNoticeCopy.sectionTitle,
                noticeTitle: "\(displayHost) · \(effectiveSwitchEnabled ? "새 대화 계정 선택 허용됨" : "조회 전용")",
                noticeBody: FailoverNoticeCopy.hostManagedBody,
                onTroubleshoot: { showTroubleshoot = true }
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
                InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: "연결 계정 정보를 불러오지 못했습니다", detail: errorMessage)
                Button("다시 확인", action: onRetryLoad).buttonStyle(SurfaceSecondaryButtonStyle()).accessibilityIdentifier("accounts-retry")
            }
            ForEach(state.slices) { slice in
                ProviderConnectedAccountsCardView(
                    slice: slice,
                    selectedAccountId: state.selectedNewChatAccounts[slice.provider],
                    onSelectAccount: { selectedAccount = $0 }
                ).equatable()
            }
        }
        .sheet(item: $selectedAccount) { account in
            ConnectedAccountDetailSheet(
                account: account,
                hostName: displayHost,
                isSelectedForNewChat: state.selectedNewChatAccounts[account.provider] == account.id,
                canSwitch: effectiveSwitchEnabled && account.isVerified,
                onSelect: {
                    onSelectConversationAccount?(account)
                    selectedAccount = nil
                },
                onRecheck: {
                    onRetryLoad()
                    selectedAccount = nil
                },
                onDismiss: { selectedAccount = nil }
            )
        }
        .sheet(isPresented: $showTroubleshoot) {
            ConnectedAccountsTroubleshootSheet(
                slices: state.slices,
                onRecheck: {
                    onRetryLoad()
                    showTroubleshoot = false
                },
                onDismiss: { showTroubleshoot = false }
            )
        }
    }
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
    let selectedAccountId: String?
    let onSelectAccount: (ProviderAccountItem) -> Void
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice && lhs.selectedAccountId == rhs.selectedAccountId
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
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text("\(slice.providerName) (\(accounts.count))").font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                Text("호스트 연결 안내 · 모바일에서 등록/로그아웃 불가").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            if let err = slice.errorMessage { Text(err).font(AgentFlowFont.xxs).foregroundStyle(palette.failed) }
            Rectangle().fill(palette.line).frame(height: 1)
            if accounts.isEmpty {
                Text(slice.usesLogin ? "연결된 컴퓨터에 등록된 계정이 없습니다." : ProviderDirectory.noLoginNotice)
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                ForEach(accounts) { account in
                    let recovery = AccountRecoveryClassifier.classify(account)
                    let subtitle = recovery?.title ?? quotaSummaryLine(for: account)
                    HStack(spacing: AgentFlowSpace.u2) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            HStack(spacing: AgentFlowSpace.u1) {
                                Text(account.displayLabel).font(AgentFlowFont.ui).foregroundStyle(palette.fg).lineLimit(1)
                                if selectedAccountId == account.id {
                                    StatusPill(text: "새 대화 선택됨", tone: .done)
                                }
                            }
                            Text(subtitle).font(AgentFlowFont.monoSmall).foregroundStyle((account.isLimited || recovery != nil) ? palette.failed : palette.fg3)
                        }
                        Spacer(minLength: 0)
                        Button("상세") { onSelectAccount(account) }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("connected-account-detail-\(account.provider.wire)-\(account.id)")
                    }
                    .frame(minHeight: 44)
                    .accessibilityElement(children: .contain)
                    .accessibilityIdentifier("connected-account-\(account.provider.wire)-\(account.id)")
                }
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
    let isSelectedForNewChat: Bool
    let canSwitch: Bool
    let onSelect, onRecheck, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let recovery = AccountRecoveryClassifier.classify(account)
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("\(account.providerName) · \(account.displayLabel)")
                    .font(AgentFlowFont.title)
                    .foregroundStyle(palette.fg)
                if account.isApiKeyBilling {
                    Text("API 키 과금 방식 · 구독 사용량 한도와 분리되어 집계됩니다.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                } else if !account.quotaWindows.isEmpty {
                    ForEach(account.quotaWindows) { win in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text("\(win.label): \(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: win.remainingPercent, isLimited: win.isLimited))")
                                .font(AgentFlowFont.body)
                                .foregroundStyle(win.isLimited ? palette.failed : palette.fg2)
                            if let reset = win.resetsAt, !reset.isEmpty {
                                Text("초기화 예정: \(reset)").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                            }
                        }
                    }
                } else {
                    Text(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: account.remainingPercent, isLimited: account.isLimited))
                        .font(AgentFlowFont.body)
                        .foregroundStyle(account.isLimited ? palette.failed : palette.fg2)
                    if let reset = account.resetsAt, !reset.isEmpty {
                        Text("초기화 예정: \(reset)").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    }
                }
                if let usageChecked = account.usageCheckedAt, !usageChecked.isEmpty {
                    Text("사용량 마지막 확인: \(usageChecked)").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                if let authChecked = account.lastCheckedAt, !authChecked.isEmpty {
                    Text("인증 상태 확인: \(authChecked)").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                if let recovery {
                    InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: recovery.title, detail: recovery.detail)
                }
                Text("\(hostName)의 설정 → 모델 · 계정에서 공식 로그인, 별칭 변경, 로그아웃 및 프로젝트 기본값을 관리합니다. 모바일에는 CLI 자격 증명을 전송하지 않습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
                    Spacer(minLength: 0)
                    if canSwitch {
                        Button(isSelectedForNewChat ? "새 대화 계정 선택됨" : "이번 새 대화에 선택", action: onSelect)
                            .buttonStyle(AchromaticPrimaryButtonStyle())
                            .accessibilityIdentifier("mobile-pick-conversation-account")
                    } else {
                        Button("다시 확인", action: onRecheck).buttonStyle(AchromaticPrimaryButtonStyle())
                    }
                }
            }
            .padding(AgentFlowSpace.u4)
            .navigationTitle("계정 상세")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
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
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if issues.isEmpty {
                    Text("현재 확인된 계정 연결 문제가 없습니다. 일시 장애 시에는 화면과 초안을 유지하며 자동 재전송하지 않습니다.")
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                } else {
                    ForEach(issues, id: \.0.id) { acct, guide in
                        InlineNotice(
                            tone: .needs,
                            icon: "exclamationmark.triangle",
                            title: "\(acct.providerName) · \(acct.displayLabel): \(guide.title)",
                            detail: guide.detail
                        )
                    }
                }
                Spacer(minLength: 0)
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
                    Spacer(minLength: 0)
                    Button("상태 다시 확인", action: onRecheck).buttonStyle(AchromaticPrimaryButtonStyle())
                }
            }
            .padding(AgentFlowSpace.u4)
            .navigationTitle("연결 문제 확인")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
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
    let store: AccountFailoverStore
    let onOpenSettings: () -> Void
    var body: some View {
        Color.clear.frame(width: 0, height: 0).sheet(item: Binding(get: { store.state.activeLimitNotice }, set: { if $0 == nil { store.send(.dismissLimitNotice) } })) { notice in
            LimitReachedNoticeSheet(
                notice: notice,
                onOpenSettings: { store.send(.dismissLimitNotice); onOpenSettings() },
                onDismiss: { store.send(.dismissLimitNotice) }
            ).id(notice.id)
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
                StatusPill(text: "확인 필요", tone: .needs)
            }
            Text(FailoverNoticeCopy.limitReachedBody(provider: providerName, resetsAt: event.resetsAt))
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
    let onOpenSettings, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let providerDisplay = providers.name(for: notice.provider)
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("\(providerDisplay) 구독 한도에 도달했습니다").font(AgentFlowFont.title).foregroundStyle(palette.fg)
                Text(FailoverNoticeCopy.limitReachedBody(provider: providerDisplay, resetsAt: notice.resetsAt))
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
                    Spacer(minLength: 0)
                    Button(FailoverNoticeCopy.openSettingsLabel, action: onOpenSettings).buttonStyle(AchromaticPrimaryButtonStyle())
                }
            }
            .padding(AgentFlowSpace.u4)
            .navigationTitle("구독 한도 안내")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
        }
    }
}
