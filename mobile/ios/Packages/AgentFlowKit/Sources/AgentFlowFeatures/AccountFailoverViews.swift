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
    var body: some View {
        AccountFailoverSectionView(
            state: store.state.settingsSlice, onRetryLoad: { store.send(.load) },
            onToggleAutoSwitch: { store.send(.setAutoSwitch(provider: $0, enabled: $1)) },
            onMoveBackup: { store.send(.moveBackup(provider: $0, accountId: $1, delta: $2)) },
            onAddBackup: { store.send(.addBackup(provider: $0, accountId: $1)) },
            onRemoveBackup: { store.send(.removeBackup(provider: $0, accountId: $1)) }
        ).task { store.send(.load) }
    }
}

struct AccountFailoverSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    let state: AccountFailoverSettingsSlice
    let onRetryLoad: () -> Void
    let onToggleAutoSwitch: (AccountFailoverProvider, Bool) -> Void
    let onMoveBackup: (AccountFailoverProvider, String, Int) -> Void
    let onAddBackup, onRemoveBackup: (AccountFailoverProvider, String) -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            AccountFailoverHeaderView(title: FailoverNoticeCopy.sectionTitle, noticeTitle: FailoverNoticeCopy.autoSwitchLabel, noticeBody: "\(FailoverNoticeCopy.doNotAskAgainNotice)\n\(FailoverNoticeCopy.handoffNotice)")
                .equatable().id("account-failover-header")
            if state.isLoading && state.slices.allSatisfy({ $0.backupAccounts.isEmpty && $0.availableAccounts.isEmpty }) {
                Text("프로바이더 계정 설정을 불러오는 중입니다.").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            if let errorMessage = state.errorMessage {
                InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: "계정 전환 설정을 불러오지 못했습니다", detail: errorMessage)
                Button("다시 불러오기", action: onRetryLoad).buttonStyle(SurfaceSecondaryButtonStyle()).accessibilityIdentifier("failover-retry")
            }
            ForEach(state.slices) { slice in
                ProviderFailoverCardView(
                    slice: slice, onToggleAutoSwitch: { onToggleAutoSwitch(slice.provider, $0) },
                    onMoveBackup: { onMoveBackup(slice.provider, $0, $1) },
                    onAddBackup: { onAddBackup(slice.provider, $0) }, onRemoveBackup: { onRemoveBackup(slice.provider, $0) }
                ).equatable()
            }
        }
    }
}

struct AccountFailoverHeaderView: View, Equatable {
    let title, noticeTitle, noticeBody: String
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { lhs.title == rhs.title && lhs.noticeTitle == rhs.noticeTitle && lhs.noticeBody == rhs.noticeBody }
    var body: some View { AccountFailoverHeaderContent(title: title, noticeTitle: noticeTitle, noticeBody: noticeBody) }
}

private struct AccountFailoverHeaderContent: View {
    @Environment(\.accountFailoverBodyObserver) private var bodyObserver
    let title, noticeTitle, noticeBody: String
    var body: some View {
        let _ = bodyObserver?.onEvaluate("header")
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: title)
            InlineNotice(tone: .idle, icon: "info.circle", title: noticeTitle, detail: noticeBody)
        }
    }
}

struct ProviderFailoverCardView: View, Equatable {
    let slice: ProviderFailoverSlice
    let onToggleAutoSwitch: (Bool) -> Void
    let onMoveBackup: (String, Int) -> Void
    let onAddBackup, onRemoveBackup: (String) -> Void
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { lhs.slice == rhs.slice }
    var body: some View { ProviderFailoverCardContent(slice: slice, onToggleAutoSwitch: onToggleAutoSwitch, onMoveBackup: onMoveBackup, onAddBackup: onAddBackup, onRemoveBackup: onRemoveBackup) }
}

private struct ProviderFailoverCardContent: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accountFailoverBodyObserver) private var bodyObserver
    let slice: ProviderFailoverSlice
    let onToggleAutoSwitch: (Bool) -> Void
    let onMoveBackup: (String, Int) -> Void
    let onAddBackup, onRemoveBackup: (String) -> Void

    var body: some View {
        let _ = bodyObserver?.onEvaluate("provider:\(slice.provider.rawValue)")
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Toggle(isOn: Binding(get: { slice.autoSwitchOnLimit }, set: { onToggleAutoSwitch($0) })) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(slice.provider.displayName).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                    Text(slice.autoSwitchOnLimit ? "자동 전환 켜짐 · 백업 \(slice.backupAccounts.count)개" : "자동 전환 꺼짐 (기본값) · 한도 도달 시 확인")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
            }.environment(\.isEnabled, !slice.isSaving).tint(palette.ember).accessibilityIdentifier("failover-toggle-\(slice.provider.rawValue)")
            if let err = slice.errorMessage { Text(err).font(AgentFlowFont.xxs).foregroundStyle(palette.failed) }
            Rectangle().fill(palette.line).frame(height: 1)
            Text("백업 계정 순서").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg2)
            if slice.backupAccounts.isEmpty {
                Text("설정된 백업 계정이 없습니다.").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            } else {
                ForEach(slice.backupAccounts) { account in
                    let idx = slice.backupAccounts.firstIndex(where: { $0.id == account.id }) ?? 0
                    BackupAccountRowView(
                        account: account, orderNumber: idx + 1,
                        canMoveUp: idx > 0 && !slice.isSaving, canMoveDown: idx < slice.backupAccounts.count - 1 && !slice.isSaving, canRemove: !slice.isSaving,
                        onMoveUp: { onMoveBackup(account.id, -1) }, onMoveDown: { onMoveBackup(account.id, 1) }, onRemove: { onRemoveBackup(account.id) }
                    ).equatable()
                }
            }
            if !slice.availableAccounts.isEmpty {
                Rectangle().fill(palette.line).frame(height: 1)
                Text("백업에 추가할 수 있는 계정").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg3)
                ForEach(slice.availableAccounts) { account in
                    HStack(spacing: AgentFlowSpace.u2) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text(account.displayLabel).font(AgentFlowFont.ui).foregroundStyle(palette.fg2)
                            Text(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: account.remainingPercent, isLimited: account.isLimited)).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        }
                        Spacer(minLength: 0)
                        Button("백업 추가") { onAddBackup(account.id) }.environment(\.isEnabled, !slice.isSaving).buttonStyle(SurfaceSecondaryButtonStyle())
                            .accessibilityIdentifier("failover-add-\(slice.provider.rawValue)-\(account.id)")
                    }.frame(minHeight: 40)
                }
            }
        }
        .padding(AgentFlowSpace.u3).frame(maxWidth: .infinity, alignment: .leading).agentFlowCard()
        .accessibilityElement(children: .contain).accessibilityIdentifier("failover-card-\(slice.provider.rawValue)")
    }
}

struct BackupAccountRowView: View, Equatable {
    @Environment(\.colorScheme) private var colorScheme
    let account: ProviderAccountItem
    let orderNumber: Int
    let canMoveUp, canMoveDown, canRemove: Bool
    let onMoveUp, onMoveDown, onRemove: () -> Void
    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.account == rhs.account && lhs.orderNumber == rhs.orderNumber && lhs.canMoveUp == rhs.canMoveUp && lhs.canMoveDown == rhs.canMoveDown && lhs.canRemove == rhs.canRemove
    }
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u2) {
            Text("\(orderNumber).").font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(account.displayLabel).font(AgentFlowFont.ui).foregroundStyle(palette.fg).lineLimit(1)
                Text(FailoverNoticeCopy.quotaBadgeLabel(remainingPercent: account.remainingPercent, isLimited: account.isLimited))
                    .font(AgentFlowFont.monoSmall).foregroundStyle(account.isLimited ? palette.failed : palette.fg3)
            }
            Spacer(minLength: 0)
            rowIconButton("chevron.up", "\(account.displayLabel) 위로 이동", "failover-up-\(account.provider.rawValue)-\(account.id)", canMoveUp, canMoveUp ? palette.fg : palette.fg4, onMoveUp)
            rowIconButton("chevron.down", "\(account.displayLabel) 아래로 이동", "failover-down-\(account.provider.rawValue)-\(account.id)", canMoveDown, canMoveDown ? palette.fg : palette.fg4, onMoveDown)
            rowIconButton("xmark", "\(account.displayLabel) 백업에서 빼기", "failover-remove-\(account.provider.rawValue)-\(account.id)", canRemove, canRemove ? palette.fg2 : palette.fg4, onRemove)
        }.frame(minHeight: 44).accessibilityElement(children: .contain).accessibilityIdentifier("failover-backup-\(account.provider.rawValue)-\(account.id)")
    }
    private func rowIconButton(_ systemName: String, _ label: String, _ identifier: String, _ enabled: Bool, _ tint: Color, _ action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: systemName).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle()) }
            .environment(\.isEnabled, enabled).buttonStyle(.plain).foregroundStyle(tint).accessibilityLabel(label).accessibilityIdentifier(identifier)
    }
}

struct AccountFailoverToastHost: View {
    let store: AccountFailoverStore
    let onOpenSettings: () -> Void
    var body: some View {
        if let toast = store.state.activeFailoverToast {
            FailoverToastBannerView(event: toast, onOpenSettings: { store.send(.dismissFailoverToast); onOpenSettings() }, onDismiss: { store.send(.dismissFailoverToast) })
                .padding(.horizontal, AgentFlowSpace.u4).padding(.vertical, AgentFlowSpace.u2)
        }
        if let err = store.state.shellErrorMessage {
            HStack(spacing: AgentFlowSpace.u2) {
                InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: "자동 전환 설정을 저장하지 못했습니다", detail: err)
                Button(FailoverNoticeCopy.dismissLabel) { store.send(.dismissShellError) }.buttonStyle(SurfaceSecondaryButtonStyle()).accessibilityIdentifier("failover-shell-error-dismiss")
            }.padding(.horizontal, AgentFlowSpace.u4).padding(.vertical, AgentFlowSpace.u2)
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
                onEnableAutoSwitch: { store.send(.enableAutoSwitchFromLimitNotice(notice)) },
                onOpenSettings: { store.send(.dismissLimitNotice); onOpenSettings() },
                onDismiss: { store.send(.dismissLimitNotice) }
            ).id(notice.id)
        }
    }
}

struct FailoverToastBannerView: View {
    @Environment(\.colorScheme) private var colorScheme
    let event: ProviderFailoverNotification
    let onOpenSettings, onDismiss: () -> Void
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let providerName = AccountFailoverProvider(wire: event.fromProvider)?.displayName ?? event.fromProvider
        let fromLabel = event.fromAccountLabel?.isEmpty == false ? event.fromAccountLabel! : providerName
        let toLabel = event.toAccountLabel?.isEmpty == false ? event.toAccountLabel! : (event.toProvider.flatMap { AccountFailoverProvider(wire: $0)?.displayName ?? $0 } ?? "백업 계정")
        let bodyText = (event.body?.isEmpty == false ? event.body : nil) ?? FailoverNoticeCopy.failoverToastBody(provider: providerName, fromAccount: fromLabel, toAccount: toLabel, resetsAt: event.resetsAt)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Text(event.title?.isEmpty == false ? event.title! : FailoverNoticeCopy.failoverToastTitle).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                Spacer(minLength: 0); StatusPill(text: "자동 전환", tone: .running)
            }
            Text(bodyText).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
            HStack(spacing: AgentFlowSpace.u2) {
                Spacer(minLength: 0)
                Button(FailoverNoticeCopy.openSettingsLabel, action: onOpenSettings).buttonStyle(SurfaceSecondaryButtonStyle())
                Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
            }
        }.padding(AgentFlowSpace.u3).frame(maxWidth: .infinity, alignment: .leading).agentFlowCard().accessibilityIdentifier("failover-toast-banner")
    }
}

struct LimitReachedNoticeSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let notice: ProviderLimitReachedNotice
    let onEnableAutoSwitch, onOpenSettings, onDismiss: () -> Void
    @State private var doNotAskAgain = false
    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let providerDisplay = AccountFailoverProvider(wire: notice.provider)?.displayName ?? notice.provider
        let title = notice.allBackupsLimited ? FailoverNoticeCopy.allBackupsLimitedTitle(provider: providerDisplay) : "\(providerDisplay) 사용 한도에 도달했습니다"
        let base = notice.message.isEmpty ? "사용 한도에 도달했습니다." : notice.message
        let bodyText = notice.allBackupsLimited ? FailoverNoticeCopy.allBackupsLimitedBody(provider: providerDisplay, earliestResetsAt: notice.resetsAt) : (notice.resetsAt?.isEmpty == false ? "\(base)\n초기화 예정: \(notice.resetsAt!)" : base)
        NavigationStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text(title).font(AgentFlowFont.title).foregroundStyle(palette.fg)
                Text(bodyText).font(AgentFlowFont.body).foregroundStyle(palette.fg2)
                Text(FailoverNoticeCopy.handoffNotice).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                if !notice.allBackupsLimited {
                    Toggle(isOn: $doNotAskAgain) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            Text(FailoverNoticeCopy.doNotAskAgainLabel(provider: providerDisplay)).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                            Text(FailoverNoticeCopy.doNotAskAgainNotice).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                        }
                    }.tint(palette.ember).accessibilityIdentifier("limit-modal-do-not-ask")
                }
                Spacer(minLength: 0)
                HStack(spacing: AgentFlowSpace.u2) {
                    Button(FailoverNoticeCopy.dismissLabel, action: onDismiss).buttonStyle(SurfaceSecondaryButtonStyle())
                    Button(!notice.allBackupsLimited && doNotAskAgain ? "자동 전환 켜기" : FailoverNoticeCopy.openSettingsLabel, action: !notice.allBackupsLimited && doNotAskAgain ? onEnableAutoSwitch : onOpenSettings).buttonStyle(AchromaticPrimaryButtonStyle())
                }
            }.padding(AgentFlowSpace.u4).screenBackground(palette).navigationTitle("사용 한도 안내").onChange(of: notice) { _, _ in doNotAskAgain = false }
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
        }
    }
}
