import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 알림함: server inbox items. Read state is kept on this device only.
public struct NotificationsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let store: NotificationsStore
    private let onOpen: (NotificationItem) -> Void

    public init(store: NotificationsStore, onOpen: @escaping (NotificationItem) -> Void) {
        self.store = store
        self.onOpen = onOpen
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = store.state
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
                Text("안 읽음도 오류도 없으면 그 필터는 사라집니다.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                if let error = state.errorMessage {
                    RefusalNoticeBanner(title: "알림을 불러오지 못했습니다", detail: error)
                } else if state.visibleItems.isEmpty && !state.isLoading {
                    EmptyStateCard(title: "알림이 없습니다", detail: "확인이 필요하거나 작업이 막히면 여기에 쌓입니다.")
                }
                ForEach(state.visibleItems) { item in
                    let unread = !state.readIds.contains(item.id)
                    Button {
                        store.send(.markRead(item.id))
                        onOpen(item)
                    } label: {
                        HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
                            DsGlyphView(
                                item.kind.cardState.glyph,
                                size: 16,
                                color: palette.color(for: item.kind.cardState.tone)
                            )
                            .padding(.top, AgentFlowSpace.u0_5)
                            VStack(alignment: .leading, spacing: AgentFlowLegacySpace.v5) {
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    if unread {
                                        Circle()
                                            .fill(palette.needs)
                                            .frame(width: 6, height: 6)
                                    }
                                    Text(item.title)
                                        .font(AgentFlowFont.ui.weight(unread ? .semibold : .regular))
                                        .foregroundStyle(palette.fg)
                                        .multilineTextAlignment(.leading)
                                }
                                HStack(spacing: AgentFlowSpace.u1_5) {
                                    if let label = UserFacingCopy.boardKindLabelKo(item.rawKind) {
                                        KindTag(label)
                                    } else {
                                        CardStateBadge(state: item.kind.cardState)
                                    }
                                    if item.isError { KindTag("오류") }
                                    if let createdAt = item.createdAt {
                                        Text(RelativeAge.label(from: createdAt, now: Date()))
                                            .font(AgentFlowFont.monoSmall)
                                            .foregroundStyle(palette.fg4)
                                    }
                                }
                            }
                            Spacer(minLength: 0)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, minHeight: 56, alignment: .leading)
                        .agentFlowCard()
                    }
                    .buttonStyle(TactileCardButtonStyle())
                }

                SectionHeading(text: "푸시 본문")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("\"봇 이름: 종류 승인 필요\"")
                        .font(AgentFlowFont.mono.weight(.semibold)).foregroundStyle(palette.fg)
                    Text("고정 형식입니다. 금액·수신자·해시는 본문에 넣지 않습니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .refreshable { store.send(.load) }
        .screenBackground(palette)
        .navigationTitle("알림함")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button("모두 읽음") { store.send(.markAllRead) }
                    .foregroundStyle(state.unreadCount == 0 ? palette.fg3 : palette.accent)
                    .disabled(state.unreadCount == 0)
            }
        }
    }
}
