import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

typealias SessionDetailFetch = @Sendable (String) async throws -> ProjectSessionDetail

struct SearchHitTarget: Hashable {
    let sessionId: String
    let itemId: String
    let projectId: String
    let projectName: String
    let title: String
}

@MainActor
struct SearchHitHost {
    let makeStore: @MainActor (@escaping SessionDetailFetch) -> ProjectSessionStore
    let conversation: @MainActor (SearchHitTarget, ProjectSessionStore) -> ProjectSessionView
}

extension SearchHitHost {
    init(
        stores: AppStores,
        onOpenProjectDiff: ((String) -> Void)? = nil,
        onOpenHostSwitcher: (() -> Void)? = nil
    ) {
        self.init(
            makeStore: { stores.searchHitSessionStore($0) },
            conversation: { target, store in
                let connection = stores.connection.state
                let normalizedProjectId = target.projectId.trimmingCharacters(in: .whitespacesAndNewlines)
                return ProjectSessionView(
                    sessionId: target.sessionId,
                    projectName: target.projectName,
                    initialTitle: target.title,
                    store: store,
                    modelRepository: stores.composerModelRepository,
                    realtimeClient: stores.roomRealtimeClient,
                    cachedSession: stores.projects.state.projects
                        .first { !normalizedProjectId.isEmpty && $0.id == normalizedProjectId }?.sessions.first { $0.id == target.sessionId }
                        ?? stores.projects.state.projectlessSessions.first { $0.id == target.sessionId },
                    sessionScope: connection.activeProfile?.scope,
                    estopActive: stores.halt.state.estop.active,
                    hostMode: stores.hostMode.state.status?.mode,
                    hostId: connection.activeProfile?.id,
                    projectId: normalizedProjectId.isEmpty ? nil : normalizedProjectId,
                    workItemsAuthContextKey: "\(connection.activeProfile?.id ?? "offline"):\(connection.pairedGeneration):\(connection.activeProfile?.scope.rawValue ?? "none"):\(connection.shouldPollInForeground ? "1" : "0")",
                    workItemsSheetScopeKey: "\(target.projectId)|\(target.sessionId)|\(connection.activeProfile?.id ?? "offline")|\(connection.pairedGeneration)",
                    workItemsIsExpired: connection.requiresRepair,
                    workItemsRepository: connection.workspace?.workItemsRepository(),
                    projectsStore: stores.projects,
                    connectionStore: stores.connection,
                    recallClient: connection.workspace?.conversationRecallClient(),
                    onOpenProjectDiff: onOpenProjectDiff,
                    onOpenHostSwitcher: onOpenHostSwitcher,
                    hostResourcesStore: stores.hostResources,
                    hasPendingApproval: stores.inbox.state.approvals.contains { $0.source == .sessionTool && $0.botId == target.sessionId },
                    secretRequestRepository: connection.workspace?.secretRequestClient()
                )
            }
        )
    }
}

private struct SearchHitHostKey: EnvironmentKey {
    static let defaultValue: SearchHitHost? = nil
}

extension EnvironmentValues {
    var searchHitHost: SearchHitHost? {
        get { self[SearchHitHostKey.self] }
        set { self[SearchHitHostKey.self] = newValue }
    }
}

@Observable
@MainActor
final class TranscriptFocus {
    let itemId: String
    private(set) var anchor: SessionWindow.Anchor?
    private(set) var resumesAtMessageId: String?
    private(set) var hasEarlierTurns = false
    @ObservationIgnored var hasScrolled = false
    @ObservationIgnored var openedSendToken = 0

    init(itemId: String) {
        self.itemId = itemId
    }

    var anchorMessageId: String? { anchor?.messageId }

    var notice: (title: String, detail: String)? {
        switch anchor {
        case .sameTurn?: ("검색한 자리", "찾은 내용은 이 화면에 보이지 않는 항목이에요. 그 항목이 있던 차례를 보여 드려요.")
        case .missing?: ("찾은 메시지를 보여 드릴 수 없어요", "지워졌거나 이 화면에 보이지 않는 항목이에요.")
        case .message?, nil: nil
        }
    }

    func followsLatest(sendToken: Int) -> Bool {
        anchor == .missing || sendToken > openedSendToken
    }

    func detailFetch(_ workspace: WorkspaceClient?) -> SessionDetailFetch {
        let itemId = itemId
        return { sessionId in
            guard let workspace else { throw DomainError.noActiveProfile }
            let window = try await workspace.sessionWindow(sessionId: sessionId, itemId: itemId)
            try Task.checkCancellation()
            await self.record(window)
            return window.detail
        }
    }

    private func record(_ window: SessionWindow) {
        guard !Task.isCancelled else { return }
        anchor = window.anchor
        resumesAtMessageId = window.resumesAtMessageId
        hasEarlierTurns = window.hasEarlierTurns
    }
}

struct SearchHitConversationScreen: View {
    let target: SearchHitTarget
    let host: SearchHitHost
    let workspace: WorkspaceClient?
    @State private var focus: TranscriptFocus
    @State private var store: ProjectSessionStore?

    init(target: SearchHitTarget, host: SearchHitHost, workspace: WorkspaceClient?) {
        self.target = target
        self.host = host
        self.workspace = workspace
        _focus = State(initialValue: TranscriptFocus(itemId: target.itemId))
    }

    var body: some View {
        Group {
            if let store {
                host.conversation(target, store).focusing(focus)
            } else {
                ProgressView()
            }
        }
        .task {
            guard store == nil else { return }
            let made = host.makeStore(focus.detailFetch(workspace))
            focus.openedSendToken = made.state.nextSendToken
            store = made
        }
    }
}

struct SearchHitNotice: View {
    @Environment(\.colorScheme) private var colorScheme
    let focus: TranscriptFocus

    var body: some View {
        if let notice = focus.notice {
            RefusalNoticeBanner(title: notice.title, detail: notice.detail)
                .accessibilityIdentifier("session-search-notice")
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(maxWidth: .infinity)
                .background(AgentFlowPalette.resolved(for: colorScheme).s2)
        }
    }
}

struct SearchHitWindowLine: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Text("찾은 메시지와 최근 대화만 불러왔어요.")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg3)
            .fixedSize(horizontal: false, vertical: true)
    }
}

struct SearchHitGapLine: View {
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Text("중간 대화는 생략했어요")
            .font(AgentFlowFont.xxs)
            .foregroundStyle(AgentFlowPalette.resolved(for: colorScheme).fg3)
            .frame(maxWidth: .infinity)
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("session-search-gap")
    }
}

struct SearchHitAnchor: ViewModifier {
    let messageId: String
    let focus: TranscriptFocus?

    func body(content: Content) -> some View {
        if focus?.anchorMessageId == messageId {
            content
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("session-search-anchor")
        } else {
            content
        }
    }
}

struct SearchHitScroll: ViewModifier {
    let focus: TranscriptFocus?
    let proxy: ScrollViewProxy
    let isShown: Bool

    func body(content: Content) -> some View {
        content.task(id: isShown) {
            guard isShown, let focus, !focus.hasScrolled, let messageId = focus.anchorMessageId else { return }
            do { try await Task.sleep(for: .milliseconds(100)) } catch { return }
            proxy.scrollTo(messageId, anchor: .top)
            focus.hasScrolled = true
        }
    }
}
