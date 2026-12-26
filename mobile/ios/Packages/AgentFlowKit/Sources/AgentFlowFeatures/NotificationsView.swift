import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

public struct NotificationsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: NotificationsStore
    private let canDismiss: Bool
    private let isOffline: Bool
    private let canMutate: Bool
    private let mutationBlockedReason: String?
    private let onOpen: (NotificationItem) -> Void
    @State private var siftMode = true
    @State private var heldIds: Set<String> = []

    public init(
        store: NotificationsStore,
        canDismiss: Bool = true,
        isOffline: Bool = false,
        canMutate: Bool = true,
        mutationBlockedReason: String? = nil,
        onOpen: @escaping (NotificationItem) -> Void
    ) {
        self.store = store
        self.canDismiss = canDismiss
        self.isOffline = isOffline
        self.canMutate = canMutate
        self.mutationBlockedReason = mutationBlockedReason
        self.onOpen = onOpen
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
        let visible = state.visibleItems
        let protectedItems = visible.filter(\.isProtectedForSift)
        let siftableItems = visible.filter { !$0.isProtectedForSift }
        let allowSift = canDismiss && !isOffline
        let remainingSift = siftableItems.filter { !heldIds.contains($0.id) }
        let activeSift = remainingSift.first

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(state.visibleFilters, id: \.self) { filter in
                            FilterChip(title: filter.label, count: state.count(for: filter), isSelected: state.filter == filter) {
                                store.send(.select(filter))
                            }
                        }
                    }
                }
                if let blockedReason = Self.effectiveBlockedReason(
                    canMutate: canMutate,
                    isOffline: isOffline,
                    mutationBlockedReason: mutationBlockedReason
                ) {
                    NaraNote(message: "알림 상태 변경 제한", reason: blockedReason, tone: .neutral)
                }
                if let actionError = state.actionError {
                    NaraNote(
                        message: "알림을 처리하지 못했어요",
                        reason: actionError,
                        tone: .failed,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { store.send(.clearActionError) }
                    )
                }
                if allowSift && !siftableItems.isEmpty {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Button {
                            siftMode.toggle()
                        } label: {
                            Text(siftMode ? "목록 보기" : "한 장씩 정리")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("notifications-sift-toggle")
                        Spacer(minLength: 0)
                        if !heldIds.isEmpty {
                            Button {
                                heldIds.removeAll()
                            } label: {
                                Text("보류 다시 보기")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                if let dismissNotice = state.dismissNotice, !dismissNotice.isEmpty {
                    NaraNote(
                        message: dismissNotice,
                        tone: .neutral,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { store.send(.clearDismissNotice) }
                    )
                    .accessibilityIdentifier("notifications-dismiss-notice")
                }
                if let error = state.errorMessage {
                    NaraNote(
                        message: "알림을 불러오지 못했어요",
                        reason: error,
                        tone: .failed,
                        actionTitle: NaraCopy.retryAction,
                        onAction: { store.send(.load) }
                    )
                } else if visible.isEmpty && !state.isLoading {
                    EmptyStateCard(title: "알림이 없어요", detail: "확인이 필요하거나 작업이 막히면 여기에 쌓여요.")
                }

                if !protectedItems.isEmpty {
                    SectionHeading(text: "바로 확인할 항목 \(protectedItems.count)")
                    ForEach(protectedItems) { item in
                        notificationCard(item, state: state, palette: palette)
                    }
                }

                if !siftableItems.isEmpty {
                    SectionHeading(text: "알림 정리 \(siftableItems.count)")
                    if allowSift, siftMode, let current = activeSift {
                        NaraSift(
                            remainingCount: remainingSift.count,
                            aiGuessReason: nil,
                            onAccept: {
                                store.send(.markRead(current.id))
                                heldIds.remove(current.id)
                                onOpen(current)
                            },
                            onReject: {
                                guard !state.dismissingIds.contains(current.id),
                                      !state.mutatingIds.contains(current.id) else { return }
                                heldIds.remove(current.id)
                                store.send(.dismiss(current.id))
                            },
                            onHold: {
                                heldIds.insert(current.id)
                            }
                        ) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                Text(verbatim: current.title)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                    .fixedSize(horizontal: false, vertical: true)
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    if let label = UserFacingCopy.boardKindLabelKo(current.rawKind) {
                                        KindTag(label)
                                    } else if let raw = current.rawKind, !raw.isEmpty {
                                        KindTag(raw)
                                    } else {
                                        CardStateBadge(state: current.kind.cardState)
                                    }
                                    if current.isError { KindTag("오류") }
                                    if let createdAt = current.createdAt {
                                        Text(RelativeAge.label(from: createdAt, now: Date()))
                                            .font(AgentFlowFont.monoSmall)
                                            .foregroundStyle(palette.fg4)
                                    }
                                }
                            }
                        }
                        .disabled(state.dismissingIds.contains(current.id) || state.mutatingIds.contains(current.id))
                        .accessibilityIdentifier("notifications-sift-card")
                    } else {
                        ForEach(siftableItems) { item in
                            notificationCard(item, state: state, palette: palette)
                        }
                    }
                }

                NaraNote(
                    message: "푸시 본문",
                    reason: "\"봇 이름: 종류 승인 필요\" 고정 형식이에요. 금액·수신자·해시는 본문에 넣지 않아요.",
                    tone: .neutral
                )
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .onChange(of: state.snapshotRevision) { _, _ in
            heldIds.removeAll()
        }
        .refreshable { store.send(.load) }
        .screenBackground(palette)
        .navigationTitle("알림함")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("모두 읽음") {
                    heldIds.removeAll()
                    store.send(.markAllRead)
                }
                .foregroundStyle(state.unreadCount == 0 ? palette.fg3 : palette.fg)
                .disabled(state.unreadCount == 0)
            }
        }
    }

    nonisolated public static func canRunMutationAction(canMutate: Bool, isOffline: Bool, isMutating: Bool) -> Bool {
        canMutate && !isOffline && !isMutating
    }

    nonisolated public static func canRunDismissAction(canDismiss: Bool, isOffline: Bool, isMutating: Bool) -> Bool {
        canDismiss && !isOffline && !isMutating
    }

    nonisolated public static func effectiveBlockedReason(
        canMutate: Bool,
        isOffline: Bool,
        mutationBlockedReason: String?
    ) -> String? {
        if !canMutate, let mutationBlockedReason, !mutationBlockedReason.isEmpty {
            return mutationBlockedReason
        }
        if isOffline {
            if let mutationBlockedReason, !mutationBlockedReason.isEmpty {
                return mutationBlockedReason
            }
            return "Nara에 연결되어 있지 않아 알림을 해결·다시 시도·숨기기할 수 없어요."
        }
        return nil
    }

    private func notificationCard(_ item: NotificationItem, state: NotificationsState, palette: AgentFlowPalette) -> some View {
        let unread = !state.readIds.contains(item.id)
        let isMutating = state.mutatingIds.contains(item.id) || state.dismissingIds.contains(item.id)
        let allowMutateAction = Self.canRunMutationAction(
            canMutate: canMutate,
            isOffline: isOffline,
            isMutating: isMutating
        )
        let allowDismissAction = Self.canRunDismissAction(
            canDismiss: canDismiss,
            isOffline: isOffline,
            isMutating: isMutating
        )
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            notificationRow(item, unread: unread, palette: palette)
            if !item.isApproval && !item.isProtectedForSift {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    if item.isError {
                        Button(isMutating ? "처리 중…" : "다시 시도") {
                            store.send(.retry(item.id))
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .disabled(!allowMutateAction)
                        .accessibilityIdentifier("notification-retry-\(item.id)")
                    }
                    Button("해결") {
                        store.send(.resolve(item.id))
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .disabled(!allowMutateAction)
                    .accessibilityIdentifier("notification-resolve-\(item.id)")
                    Button("숨기기") {
                        store.send(.dismiss(item.id))
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .disabled(!allowDismissAction)
                    .accessibilityIdentifier("notification-dismiss-\(item.id)")
                }
            }
        }
    }

    private func notificationRow(_ item: NotificationItem, unread: Bool, palette: AgentFlowPalette) -> some View {
        let label = UserFacingCopy.boardKindLabelKo(item.rawKind)
            ?? (item.rawKind?.isEmpty == false ? item.rawKind : nil)
        let trailing = item.createdAt.map { RelativeAge.label(from: $0, now: Date()) }
        let rowState: NaraRowState = item.isError ? .failed : (unread ? .waiting : .normal)
        return NaraRow(
            title: item.title,
            subtitle: item.isError ? [label, "오류"].compactMap { $0 }.joined(separator: " · ") : label,
            trailingText: trailing,
            state: rowState,
            action: {
                store.send(.markRead(item.id))
                heldIds.remove(item.id)
                onOpen(item)
            }
        ) {
            DsGlyphView(
                item.kind.cardState.glyph,
                size: AgentFlowComponentSize.iconMd,
                color: palette.color(for: item.kind.cardState.tone)
            )
        }
        .accessibilityIdentifier("notification-row-\(item.id)")
    }
}
