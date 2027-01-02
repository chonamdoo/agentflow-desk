import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Factory
import Foundation
import SwiftUI

public struct ProjectWorkspaceContext: Sendable, Equatable {
    public let notifications: [NotificationItem]
    public let readNotificationIds: Set<String>
    public let lastReadAt: Date?
    public let approvals: [ApprovalRequest]
    public let estopActive: Bool

    public init(
        notifications: [NotificationItem] = [],
        readNotificationIds: Set<String> = [],
        lastReadAt: Date? = nil,
        approvals: [ApprovalRequest] = [],
        estopActive: Bool = false
    ) {
        self.notifications = notifications
        self.readNotificationIds = readNotificationIds
        self.lastReadAt = lastReadAt
        self.approvals = approvals
        self.estopActive = estopActive
    }

    public static let empty = ProjectWorkspaceContext()
}

private struct ProjectWorkspaceContextKey: EnvironmentKey {
    static let defaultValue = ProjectWorkspaceContext.empty
}

public extension EnvironmentValues {
    var projectWorkspaceContext: ProjectWorkspaceContext {
        get { self[ProjectWorkspaceContextKey.self] }
        set { self[ProjectWorkspaceContextKey.self] = newValue }
    }
}

public enum ProjectConversationFilter: String, CaseIterable, Identifiable, Sendable {
    case all
    case running
    case waiting
    case unread

    public var id: String { rawValue }

    public var label: String {
        switch self {
        case .all: return "전체"
        case .running: return "진행 중"
        case .waiting: return "답 기다림"
        case .unread: return "안 읽음"
        }
    }
}

public struct ProjectConversationFilterCounts: Sendable, Equatable {
    public let all: Int
    public let running: Int
    public let waiting: Int
    public let unread: Int

    public init(all: Int, running: Int, waiting: Int, unread: Int) {
        self.all = all
        self.running = running
        self.waiting = waiting
        self.unread = unread
    }

    public func count(for filter: ProjectConversationFilter) -> Int {
        switch filter {
        case .all: return all
        case .running: return running
        case .waiting: return waiting
        case .unread: return unread
        }
    }
}

public struct PrioritizedProjectSession: Identifiable, Sendable, Equatable {
    public let project: ProjectSummary
    public let session: ProjectSessionSummary
    public let requestTitle: String?
    public let needsYou: Bool
    public let isRunning: Bool
    public let isUnread: Bool

    public var id: String { "\(project.id)::\(session.id)" }

    public init(
        project: ProjectSummary,
        session: ProjectSessionSummary,
        requestTitle: String?,
        needsYou: Bool,
        isRunning: Bool,
        isUnread: Bool
    ) {
        self.project = project
        self.session = session
        self.requestTitle = requestTitle
        self.needsYou = needsYou
        self.isRunning = isRunning
        self.isUnread = isUnread
    }
}

public struct ProjectSessionProjection: Sendable, Equatable {
    public static let priorityGroupLimit = 5
    private static let waitingStatuses: Set<String> = ["waiting", "needs_you", "waiting_approval"]

    public let counts: ProjectConversationFilterCounts
    public let needsYou: [PrioritizedProjectSession]
    public let running: [PrioritizedProjectSession]
    public let items: [PrioritizedProjectSession]

    public var matchedCount: Int { items.count }

    public static func isUnread(
        _ item: NotificationItem,
        readIds: Set<String>,
        lastReadAt: Date?
    ) -> Bool {
        guard item.isOpen, !readIds.contains(item.id) else { return false }
        if let lastReadAt, let createdAt = item.createdAt {
            return createdAt > lastReadAt
        }
        return true
    }

    public static func displayTitle(for session: ProjectSessionSummary) -> String {
        let trimmed = session.title.trimmingCharacters(in: .whitespacesAndNewlines)
        let lower = trimmed.lowercased()
        if lower.isEmpty || lower == "orchestrator session" || lower == "orchestrator" {
            return session.role.trimmingCharacters(in: .whitespacesAndNewlines)
                .caseInsensitiveCompare("orchestrator") == .orderedSame ? "총괄 대화" : "일반 대화"
        }
        return session.title
    }

    public static func projectlessBadge(for session: ProjectSessionSummary) -> String {
        session.role.trimmingCharacters(in: .whitespacesAndNewlines)
            .caseInsensitiveCompare("orchestrator") == .orderedSame ? "총괄" : "일반 대화"
    }

    public static func projectlessPlaceholder(for session: ProjectSessionSummary) -> ProjectSummary {
        ProjectSummary(
            id: "",
            name: projectlessBadge(for: session),
            path: "",
            activeSessions: session.isActiveTurn ? 1 : 0,
            needsYouCount: 0,
            cardState: session.linkedCardState ?? .idle,
            defaultProvider: session.provider,
            defaultModel: session.model,
            sessions: [session]
        )
    }

    public static func build(
        projects: [ProjectSummary],
        projectlessSessions: [ProjectSessionSummary] = [],
        notifications: [NotificationItem] = [],
        approvals: [ApprovalRequest] = [],
        query: String = "",
        filter: ProjectConversationFilter = .all,
        readNotificationIds: Set<String> = [],
        lastReadAt: Date? = nil
    ) -> ProjectSessionProjection {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        var openNeedsBySession: [String: NotificationItem] = [:]
        var unreadSessionIds = Set<String>()

        for item in notifications {
            guard let sessionId = item.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
                  !sessionId.isEmpty else { continue }
            if item.isOpen && item.kind.cardState == .needsYou {
                if let existing = openNeedsBySession[sessionId] {
                    if (item.createdAt ?? .distantPast) > (existing.createdAt ?? .distantPast) {
                        openNeedsBySession[sessionId] = item
                    }
                } else {
                    openNeedsBySession[sessionId] = item
                }
            }
            if isUnread(item, readIds: readNotificationIds, lastReadAt: lastReadAt) {
                unreadSessionIds.insert(sessionId)
            }
        }

        var approvalByRun: [String: ApprovalRequest] = [:]
        for approval in approvals {
            let runId = approval.runId.trimmingCharacters(in: .whitespacesAndNewlines)
            guard !runId.isEmpty else { continue }
            if let existing = approvalByRun[runId] {
                if approval.createdAt > existing.createdAt {
                    approvalByRun[runId] = approval
                }
            } else {
                approvalByRun[runId] = approval
            }
        }

        var allItems: [PrioritizedProjectSession] = []
        var seenSessionIds = Set<String>()
        func appendSession(_ session: ProjectSessionSummary, project: ProjectSummary) {
            guard !session.isArchived, seenSessionIds.insert(session.id).inserted else { return }
            let needEntry = openNeedsBySession[session.id]
            let runApproval = session.afRun.flatMap { approvalByRun[$0] }
            let approvalTitle: String? = {
                guard let runApproval else { return nil }
                let candidates = [runApproval.title, runApproval.summary?.target ?? "", runApproval.authorityTarget]
                return candidates.first { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }
            }()
            let matchesQuery: Bool = {
                guard !trimmed.isEmpty else { return true }
                if project.name.localizedStandardContains(trimmed) { return true }
                if ProjectSessionProjection.displayTitle(for: session).localizedStandardContains(trimmed) { return true }
                if let needTitle = needEntry?.title, needTitle.localizedStandardContains(trimmed) { return true }
                if let approvalTitle, approvalTitle.localizedStandardContains(trimmed) { return true }
                if let target = runApproval?.authorityTarget, target.localizedStandardContains(trimmed) { return true }
                return false
            }()
            guard matchesQuery else { return }

            let normalizedStatus = session.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let needsYou = needEntry != nil
                || runApproval != nil
                || session.linkedCardState == .needsYou
                || waitingStatuses.contains(normalizedStatus)
            let isRunning = session.isActiveTurn
            let isUnread = unreadSessionIds.contains(session.id)
            let requestTitle = needEntry?.title.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
                ? needEntry?.title
                : approvalTitle

            allItems.append(
                PrioritizedProjectSession(
                    project: project,
                    session: session,
                    requestTitle: needsYou ? requestTitle : nil,
                    needsYou: needsYou,
                    isRunning: isRunning,
                    isUnread: isUnread
                )
            )
        }
        for project in projects {
            for session in project.sessions where session.projectId == project.id {
                appendSession(session, project: project)
            }
        }
        for session in projectlessSessions where session.projectId.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            appendSession(session, project: Self.projectlessPlaceholder(for: session))
        }

        allItems.sort { ($0.session.updatedAt ?? .distantPast) > ($1.session.updatedAt ?? .distantPast) }

        let counts = ProjectConversationFilterCounts(
            all: allItems.count,
            running: allItems.filter(\.isRunning).count,
            waiting: allItems.filter(\.needsYou).count,
            unread: allItems.filter(\.isUnread).count
        )

        let filtered: [PrioritizedProjectSession]
        switch filter {
        case .all:
            filtered = allItems
        case .running:
            filtered = allItems.filter(\.isRunning)
        case .waiting:
            filtered = allItems.filter(\.needsYou)
        case .unread:
            filtered = allItems.filter(\.isUnread)
        }

        return ProjectSessionProjection(
            counts: counts,
            needsYou: filtered.filter(\.needsYou),
            running: filtered.filter { $0.isRunning && !$0.needsYou },
            items: filtered
        )
    }

    public static func visibleSlice(
        _ group: [PrioritizedProjectSession],
        expanded: Bool,
        limit: Int = priorityGroupLimit
    ) -> (items: [PrioritizedProjectSession], hiddenCount: Int, showsToggle: Bool) {
        guard group.count > limit else {
            return (group, 0, false)
        }
        if expanded {
            return (group, 0, true)
        }
        return (Array(group.prefix(limit)), group.count - limit, true)
    }
}

struct NaraConversationFilterCapsules: View {
    @Environment(\.colorScheme) private var scheme
    @Binding var selected: ProjectConversationFilter
    let counts: ProjectConversationFilterCounts
    var gridLayout: Bool = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        Group {
            if gridLayout {
                LazyVGrid(
                    columns: [
                        GridItem(.flexible(), spacing: AgentFlowSpace.u1_5),
                        GridItem(.flexible(), spacing: AgentFlowSpace.u1_5)
                    ],
                    spacing: AgentFlowSpace.u1_5
                ) {
                    ForEach(ProjectConversationFilter.allCases) { filter in
                        filterButton(filter, palette: palette, fillsWidth: true)
                    }
                }
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: AgentFlowSpace.u1_5) {
                        ForEach(ProjectConversationFilter.allCases) { filter in
                            filterButton(filter, palette: palette, fillsWidth: false)
                        }
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("project-filter-capsules")
    }

    private func filterButton(
        _ filter: ProjectConversationFilter,
        palette: AgentFlowPalette,
        fillsWidth: Bool
    ) -> some View {
        let isSelected = selected == filter
        let count = counts.count(for: filter)
        return Button {
            selected = filter
        } label: {
            HStack(spacing: AgentFlowSpace.u1) {
                Text(filter.label)
                    .font(AgentFlowFont.xxs.weight(isSelected ? .semibold : .medium))
                    .foregroundStyle(isSelected ? palette.fg : palette.fg3)
                    .lineLimit(1)
                Text("\(count)")
                    .font(AgentFlowFont.xxxs)
                    .monospacedDigit()
                    .foregroundStyle(isSelected ? palette.fg2 : palette.fg4)
                    .lineLimit(1)
            }
            .padding(.horizontal, AgentFlowSpace.u2_5)
            .frame(maxWidth: fillsWidth ? .infinity : nil, minHeight: AgentFlowComponentSize.controlMd)
            .background(
                Capsule(style: .continuous)
                    .fill(isSelected ? palette.sel : palette.s1)
            )
            .contentShape(Capsule(style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
        .accessibilityIdentifier("project-filter-\(filter.rawValue)")
    }
}

struct NaraPrioritySessionGroupsView<RowFooter: View>: View {
    @Environment(\.colorScheme) private var scheme
    let projection: ProjectSessionProjection
    @Binding var needsYouExpanded: Bool
    @Binding var runningExpanded: Bool
    let excludingSessionIds: Set<String>
    let prioritizePinned: Bool
    let showsPinBadge: Bool
    let onOpen: (ProjectSessionSummary, ProjectSummary) -> Void
    let onResetFilter: (() -> Void)?
    let onTogglePin: ((ProjectSessionSummary) -> Void)?
    let rowFooter: (PrioritizedProjectSession) -> RowFooter

    init(
        projection: ProjectSessionProjection,
        needsYouExpanded: Binding<Bool>,
        runningExpanded: Binding<Bool>,
        excludingSessionIds: Set<String> = [],
        prioritizePinned: Bool = false,
        showsPinBadge: Bool = false,
        onOpen: @escaping (ProjectSessionSummary, ProjectSummary) -> Void,
        onResetFilter: (() -> Void)?,
        onTogglePin: ((ProjectSessionSummary) -> Void)? = nil,
        @ViewBuilder rowFooter: @escaping (PrioritizedProjectSession) -> RowFooter
    ) {
        self.projection = projection
        _needsYouExpanded = needsYouExpanded
        _runningExpanded = runningExpanded
        self.excludingSessionIds = excludingSessionIds
        self.prioritizePinned = prioritizePinned
        self.showsPinBadge = showsPinBadge
        self.onOpen = onOpen
        self.onResetFilter = onResetFilter
        self.onTogglePin = onTogglePin
        self.rowFooter = rowFooter
    }

    private func filtered(_ items: [PrioritizedProjectSession]) -> [PrioritizedProjectSession] {
        let base = excludingSessionIds.isEmpty ? items : items.filter { !excludingSessionIds.contains($0.session.id) }
        guard prioritizePinned else { return base }
        let pinned = base.filter { ConversationPinOrdering.isActivePinned($0.session) }
            .sorted { ConversationPinOrdering.pinnedBefore($0.session, $1.session) }
        let rest = base.filter { !ConversationPinOrdering.isActivePinned($0.session) }
        return pinned + rest
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let visibleNeedsYou = filtered(projection.needsYou)
        let visibleRunning = filtered(projection.running)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if !visibleNeedsYou.isEmpty {
                groupSection(
                    title: "확인 필요",
                    items: visibleNeedsYou,
                    isExpanded: $needsYouExpanded,
                    isNeedsYou: true,
                    palette: palette,
                    toggleIdentifier: "project-group-needs-you-toggle"
                )
            }
            if !visibleRunning.isEmpty {
                groupSection(
                    title: "진행 중",
                    items: visibleRunning,
                    isExpanded: $runningExpanded,
                    isNeedsYou: false,
                    palette: palette,
                    toggleIdentifier: "project-group-running-toggle"
                )
            }
            if projection.items.isEmpty, let onResetFilter {
                NaraNote(
                    message: "맞는 대화가 없어요.",
                    tone: .neutral,
                    actionTitle: "전체 보기",
                    actionIdentifier: "project-filter-reset-all",
                    onAction: onResetFilter
                )
            }
        }
    }

    @ViewBuilder
    private func groupSection(
        title: String,
        items: [PrioritizedProjectSession],
        isExpanded: Binding<Bool>,
        isNeedsYou: Bool,
        palette: AgentFlowPalette,
        toggleIdentifier: String
    ) -> some View {
        let slice = ProjectSessionProjection.visibleSlice(items, expanded: isExpanded.wrappedValue)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                Text("\(items.count)")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: AgentFlowSpace.u1)
                if slice.showsToggle {
                    Button(isExpanded.wrappedValue ? NaraCopy.collapseAction : "\(slice.hiddenCount)개 \(NaraCopy.moreAction)") {
                        isExpanded.wrappedValue.toggle()
                    }
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .buttonStyle(.plain)
                    .accessibilityIdentifier(toggleIdentifier)
                }
            }
            ForEach(slice.items) { entry in
                let subtitle = isNeedsYou
                    ? (entry.requestTitle ?? entry.project.name)
                    : entry.project.name
                let rowState: NaraRowState = isNeedsYou ? .waiting : .normal
                NaraRow(
                    title: ProjectSessionProjection.displayTitle(for: entry.session),
                    subtitle: subtitle,
                    trailingText: nil,
                    state: rowState,
                    badgeCount: isNeedsYou ? 1 : 0,
                    action: { onOpen(entry.session, entry.project) }
                ) {
                    ZStack(alignment: .topTrailing) {
                        if showsPinBadge && entry.session.isPinned {
                            Image(systemName: "pin.fill")
                                .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                                .foregroundStyle(isNeedsYou ? palette.needs : palette.fg)
                                .accessibilityLabel("고정됨")
                        } else {
                            Image(systemName: "bubble.left")
                                .font(.system(size: AgentFlowComponentSize.iconLg, weight: .regular))
                                .foregroundStyle(isNeedsYou ? palette.needs : palette.fg3)
                        }
                        if entry.isUnread {
                            Circle()
                                .fill(palette.needs)
                                .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                                .accessibilityLabel("안 읽음")
                        }
                    }
                }
                .accessibilityIdentifier("project-priority-session-\(entry.session.id)")
                .contextMenu {
                    if let onTogglePin, !entry.session.isArchived {
                        Button(entry.session.isPinned ? "고정 해제" : "고정") {
                            onTogglePin(entry.session)
                        }
                        .accessibilityIdentifier("conversation-pin-toggle-\(entry.session.id)")
                    }
                }
                rowFooter(entry)
            }
        }
    }
}

extension NaraPrioritySessionGroupsView where RowFooter == EmptyView {
    init(
        projection: ProjectSessionProjection,
        needsYouExpanded: Binding<Bool>,
        runningExpanded: Binding<Bool>,
        excludingSessionIds: Set<String> = [],
        prioritizePinned: Bool = false,
        showsPinBadge: Bool = false,
        onOpen: @escaping (ProjectSessionSummary, ProjectSummary) -> Void,
        onResetFilter: (() -> Void)?
    ) {
        self.init(
            projection: projection,
            needsYouExpanded: needsYouExpanded,
            runningExpanded: runningExpanded,
            excludingSessionIds: excludingSessionIds,
            prioritizePinned: prioritizePinned,
            showsPinBadge: showsPinBadge,
            onOpen: onOpen,
            onResetFilter: onResetFilter,
            rowFooter: { _ in EmptyView() }
        )
    }
}

@MainActor
final class ConversationPinCoordinator {
    private final class WeakBox<Value: AnyObject> {
        weak var value: Value?

        init(_ value: Value) {
            self.value = value
        }
    }

    private struct SessionEntry {
        var generation: UInt64
        var confirmedPinnedAt: String?
        var sessionId: String?
        var tailTask: Task<Void, Never>?
        var projectStores: [WeakBox<ProjectsStore>] = []
        var sessionStores: [WeakBox<ProjectSessionStore>] = []
    }

    static let shared = ConversationPinCoordinator()

    private var entries: [String: SessionEntry] = [:]

    private static func record<Value: AnyObject>(_ value: Value?, in boxes: inout [WeakBox<Value>]) {
        boxes.removeAll { $0.value == nil }
        guard let value else { return }
        let identifier = ObjectIdentifier(value)
        if !boxes.contains(where: { $0.value.map(ObjectIdentifier.init) == identifier }) {
            boxes.append(WeakBox(value))
        }
    }

    private static func apply(
        pinnedAt: String?,
        sessionId: String?,
        projectStores: [WeakBox<ProjectsStore>],
        sessionStores: [WeakBox<ProjectSessionStore>]
    ) {
        guard let sessionId else { return }
        for box in projectStores {
            box.value?.send(.sessionPinUpdated(sessionId: sessionId, pinnedAt: pinnedAt))
        }
        for box in sessionStores {
            box.value?.send(.realtimePinnedUpdated(sessionId: sessionId, pinnedAt: pinnedAt))
        }
    }

    func submit(
        key: String,
        sessionId: String? = nil,
        projects: ProjectsStore? = nil,
        sessionStore: ProjectSessionStore? = nil,
        currentPinnedAt: String?,
        optimisticPinnedAt: String?,
        applyOptimistic: (String?) -> Void,
        perform: @escaping @MainActor () async throws -> String?,
        isAccepted: @escaping @MainActor () -> Bool,
        isErrorAccepted: @escaping @MainActor (Error) -> Bool,
        onCommit: @escaping @MainActor (String?) -> Void = { _ in },
        onRollback: @escaping @MainActor (String?) -> Void = { _ in },
        onError: @escaping @MainActor (Error) -> Void = { _ in }
    ) {
        let nextGeneration: UInt64
        let previousTask: Task<Void, Never>?
        if var existing = entries[key] {
            existing.generation &+= 1
            nextGeneration = existing.generation
            previousTask = existing.tailTask
            if let sessionId {
                existing.sessionId = sessionId
            }
            Self.record(projects, in: &existing.projectStores)
            Self.record(sessionStore, in: &existing.sessionStores)
            entries[key] = existing
        } else {
            nextGeneration = 1
            previousTask = nil
            var entry = SessionEntry(
                generation: 1,
                confirmedPinnedAt: currentPinnedAt,
                sessionId: sessionId,
                tailTask: nil
            )
            Self.record(projects, in: &entry.projectStores)
            Self.record(sessionStore, in: &entry.sessionStores)
            entries[key] = entry
        }
        applyOptimistic(optimisticPinnedAt)
        let task = Task { @MainActor [weak self] in
            if let previousTask {
                await previousTask.value
            }
            guard let self else { return }
            guard isAccepted() else {
                if self.entries[key]?.generation == nextGeneration {
                    self.entries[key] = nil
                }
                return
            }
            do {
                let confirmed = try await perform()
                guard var entry = self.entries[key] else { return }
                entry.confirmedPinnedAt = confirmed
                guard entry.generation == nextGeneration else {
                    self.entries[key] = entry
                    return
                }
                self.entries[key] = nil
                guard isAccepted() else { return }
                Self.apply(
                    pinnedAt: confirmed,
                    sessionId: entry.sessionId,
                    projectStores: entry.projectStores,
                    sessionStores: entry.sessionStores
                )
                onCommit(confirmed)
            } catch {
                guard let entry = self.entries[key] else { return }
                guard entry.generation == nextGeneration else { return }
                let rollbackPinnedAt = entry.confirmedPinnedAt
                self.entries[key] = nil
                guard isErrorAccepted(error) else { return }
                Self.apply(
                    pinnedAt: rollbackPinnedAt,
                    sessionId: entry.sessionId,
                    projectStores: entry.projectStores,
                    sessionStores: entry.sessionStores
                )
                onRollback(rollbackPinnedAt)
                onError(error)
            }
        }
        entries[key]?.tailTask = task
    }
}

@MainActor
enum ConversationPinActions {
    static func toggle(
        session: ProjectSessionSummary,
        projects: ProjectsStore?,
        connection: ConnectionStore,
        sessionStore: ProjectSessionStore? = nil,
        coordinator: ConversationPinCoordinator = .shared,
        onError: ((String) -> Void)? = nil
    ) {
        guard connection.state.canEditWorkspace,
              !session.isArchived,
              let workspace = connection.state.workspace else {
            return
        }
        let targetPinned = !session.isPinned
        let optimisticPinnedAt = targetPinned ? ISO8601DateFormatter().string(from: Date()) : nil
        let request = WorkspaceRequest(connection.state)
        let key = "\(connection.state.activeProfile?.id ?? ""):\(connection.state.pairingAttemptId):\(session.id)"
        coordinator.submit(
            key: key,
            sessionId: session.id,
            projects: projects,
            sessionStore: sessionStore,
            currentPinnedAt: session.pinnedAt,
            optimisticPinnedAt: optimisticPinnedAt,
            applyOptimistic: { value in
                projects?.send(.sessionPinUpdated(sessionId: session.id, pinnedAt: value))
                sessionStore?.send(.realtimePinnedUpdated(sessionId: session.id, pinnedAt: value))
            },
            perform: {
                let updated = try await workspace.setSessionPinned(sessionId: session.id, pinned: targetPinned)
                return updated.pinnedAt
            },
            isAccepted: { request.accepts(connection) },
            isErrorAccepted: { error in request.accepts(connection, error: error) },
            onError: { error in
                onError?((error as? DomainError)?.userFacingMessageKo ?? "고정 상태를 바꾸지 못했어요. 다시 시도해 주세요.")
            }
        )
    }
}

struct NaraPinnedConversationsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let entries: [ConversationPinOrdering.PinnedEntry]
    var allPinnedIds: Set<String>? = nil
    let isFiltering: Bool
    @Binding var isExpanded: Bool
    @Binding var seenIds: Set<String>
    let onOpen: (ProjectSessionSummary, ProjectSummary?) -> Void
    let onTogglePin: ((ProjectSessionSummary) -> Void)?

    nonisolated static func nextExpansionState(
        currentExpanded: Bool,
        seenIds: Set<String>,
        allPinnedIds: Set<String>
    ) -> (isExpanded: Bool, seenIds: Set<String>) {
        let shouldExpand = !seenIds.isEmpty && !allPinnedIds.subtracting(seenIds).isEmpty
        return (shouldExpand ? true : currentExpanded, allPinnedIds)
    }

    private var isCollapsible: Bool {
        entries.count >= ConversationPinOrdering.collapseThreshold
    }

    private var showsItems: Bool {
        !isCollapsible || isExpanded || isFiltering
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let trackingIds = allPinnedIds ?? Set(entries.map(\.id))
        Group {
            if !entries.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    if isCollapsible {
                        Button {
                            isExpanded.toggle()
                        } label: {
                            headerLabel(palette: palette, collapsible: true)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("pinned-conversations-header")
                        .accessibilityValue(showsItems ? "펼침" : "접힘")
                    } else {
                        headerLabel(palette: palette, collapsible: false)
                            .accessibilityIdentifier("pinned-conversations-header")
                    }
                    if showsItems {
                        ForEach(Array(entries.enumerated()), id: \.element.id) { index, entry in
                            VStack(spacing: 0) {
                                if index > 0 {
                                    Rectangle()
                                        .fill(palette.line)
                                        .frame(height: AgentFlowBorder.hairline)
                                }
                                Button {
                                    onOpen(entry.session, entry.project)
                                } label: {
                                    HStack(spacing: AgentFlowSpace.u2) {
                                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                            Text(ProjectSessionProjection.displayTitle(for: entry.session))
                                                .font(AgentFlowFont.ui.weight(.medium))
                                                .foregroundStyle(palette.fg)
                                                .lineLimit(1)
                                                .truncationMode(.tail)
                                            if let projectName = entry.project?.name.trimmingCharacters(in: .whitespacesAndNewlines),
                                               !projectName.isEmpty {
                                                Text(projectName)
                                                    .font(AgentFlowFont.xxxs)
                                                    .foregroundStyle(palette.fg3)
                                                    .lineLimit(1)
                                            }
                                        }
                                        Spacer(minLength: AgentFlowSpace.u2)
                                    }
                                    .padding(.trailing, AgentFlowSpace.u2)
                                    .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("pinned-conversation-\(entry.session.id)")
                                .contextMenu {
                                    if let onTogglePin {
                                        Button("고정 해제") {
                                            onTogglePin(entry.session)
                                        }
                                        .accessibilityIdentifier("conversation-pin-toggle-\(entry.session.id)")
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        .onChange(of: trackingIds, initial: true) { _, nextIds in
            let next = Self.nextExpansionState(
                currentExpanded: isExpanded,
                seenIds: seenIds,
                allPinnedIds: nextIds
            )
            isExpanded = next.isExpanded
            seenIds = next.seenIds
        }
    }

    private func headerLabel(palette: AgentFlowPalette, collapsible: Bool) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Text("고정됨 · \(entries.count)")
                .font(AgentFlowFont.xxxs.weight(.bold))
                .tracking(0.8)
                .foregroundStyle(palette.fg4)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            if collapsible {
                Image(systemName: showsItems ? "chevron.up" : "chevron.down")
                    .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                    .foregroundStyle(palette.fg4)
            }
        }
        .padding(.trailing, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: collapsible ? AgentFlowComponentSize.controlMd : AgentFlowSpace.u6, alignment: .leading)
        .contentShape(Rectangle())
    }
}

struct ProjectDirectory {
    let pinned: [ProjectSummary]
    let recent: [ProjectSummary]
    let other: [ProjectSummary]
    private let projects: [ProjectSummary]

    init(_ projects: [ProjectSummary]) {
        self.projects = projects
        pinned = projects.filter { $0.pinned == true }
        recent = projects.filter { $0.pinned != true && $0.sessions.first?.updatedAt != nil }.sorted {
            ($0.sessions.first?.updatedAt ?? .distantPast) > ($1.sessions.first?.updatedAt ?? .distantPast)
        }
        other = projects.filter { $0.pinned != true && $0.sessions.first?.updatedAt == nil }
    }

    var activeSessions: [String: ProjectSessionSummary] {
        var result = [String: ProjectSessionSummary]()
        for project in projects {
            for session in project.sessions where !session.isArchived && session.projectId == project.id {
                result[session.id] = session
            }
        }
        return result
    }

    static func matches(_ projects: [ProjectSummary], query: String) -> [ProjectSummary] {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return projects }
        return projects.filter { $0.name.localizedStandardContains(trimmed) || $0.path.localizedStandardContains(trimmed) }
    }

    static func matchingEmptyProject(
        _ projects: [ProjectSummary],
        name: String,
        parentDir: String?
    ) -> ProjectSummary? {
        let trimmedName = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedName.isEmpty else { return nil }
        func normalize(_ raw: String) -> String {
            var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
            while value.count > 1, value.hasSuffix("/") {
                value.removeLast()
            }
            return value
        }
        let trimmedParent = parentDir?.trimmingCharacters(in: .whitespacesAndNewlines)
        if let trimmedParent, !trimmedParent.isEmpty {
            let base = normalize(trimmedParent)
            let expected = base == "/" ? "/\(trimmedName)" : "\(base)/\(trimmedName)"
            return projects.first { normalize($0.path) == expected }
        }
        return projects.first { project in
            let url = URL(fileURLWithPath: normalize(project.path))
            return url.lastPathComponent == trimmedName
                && url.deletingLastPathComponent().lastPathComponent == "AgentFlow"
        }
    }
}

struct WorkspaceMatches {
    struct Conversation: Identifiable {
        struct ID: Hashable {
            let project: String
            let session: String
        }

        let project: ProjectSummary
        let session: ProjectSessionSummary

        var id: ID { ID(project: project.id, session: session.id) }
    }

    let projects: [ProjectSummary]
    let conversations: [Conversation]

    private static func activeConversations(_ directory: [ProjectSummary]) -> [Conversation] {
        directory.flatMap { project in
            project.sessions.compactMap { session -> Conversation? in
                guard session.projectId == project.id, !session.isArchived else { return nil }
                return Conversation(project: project, session: session)
            }
        }
    }

    static func recentConversations(_ directory: [ProjectSummary]) -> [Conversation] {
        activeConversations(directory).sorted {
            ($0.session.updatedAt ?? .distantPast) > ($1.session.updatedAt ?? .distantPast)
        }
    }

    init(_ directory: [ProjectSummary], query: String) {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let terms = trimmed.split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !terms.isEmpty else {
            projects = []
            conversations = []
            return
        }
        func matches(_ value: String) -> Bool {
            terms.allSatisfy { value.localizedStandardContains($0) }
        }
        projects = directory.filter { matches($0.name) }
        let candidates = Self.activeConversations(directory).filter {
            matches($0.project.name + " " + ProjectSessionProjection.displayTitle(for: $0.session))
        }
        let exact = candidates.filter { ProjectSessionProjection.displayTitle(for: $0.session) == trimmed }
        conversations = exact.isEmpty ? candidates : exact
    }
}

struct WorkspaceRequest: Equatable {
    private let profileId: String?
    private let pairingAttemptId: UInt64
    private let revision: Int

    init(_ state: ConnectionState, revision: Int = 0) {
        profileId = state.activeProfile?.id
        pairingAttemptId = state.pairingAttemptId
        self.revision = revision
    }

    @MainActor
    func accepts(_ connection: ConnectionStore, error: Error? = nil) -> Bool {
        guard !Task.isCancelled, self == WorkspaceRequest(connection.state, revision: revision) else { return false }
        if let error, case DomainError.unauthorized = error { connection.send(.sessionUnauthorized) }
        return true
    }
}

extension ConnectionState {
    @MainActor var workspace: WorkspaceClient? {
        guard let activeProfile, !requiresRepair else { return nil }
        return Container.shared.liveRepository().workspace(for: activeProfile)
    }

    package var isHealthOffline: Bool {
        health?.ok == false || (health == nil && !isCheckingHealth && errorMessage != nil)
    }

    var canEditWorkspace: Bool {
        activeProfile?.scope == .standard && !requiresRepair && !isHealthOffline
    }

    package func canEditWorkspaceOnline(isHostReachableOnline: Bool) -> Bool {
        canEditWorkspace && isHostReachableOnline
    }
}

@MainActor
@Observable
final class WorkspaceAction {
    private(set) var busy = false
    var failure: String?

    func run(_ connection: ConnectionStore, operation: @escaping @Sendable (WorkspaceClient) async throws -> Void, success: @escaping @MainActor () -> Void) {
        runResult(connection, operation: operation, success: { _ in success() })
    }

    func runResult<T: Sendable>(
        _ connection: ConnectionStore,
        operation: @escaping @Sendable (WorkspaceClient) async throws -> T,
        success: @escaping @MainActor (T) -> Void
    ) {
        guard !busy, connection.state.canEditWorkspace, let client = connection.state.workspace else { return }
        let request = WorkspaceRequest(connection.state)
        busy = true
        failure = nil
        Task {
            defer { busy = false }
            do {
                let value = try await operation(client)
                guard request.accepts(connection) else { return }
                success(value)
            } catch {
                guard request.accepts(connection, error: error) else { return }
                failure = (error as? DomainError)?.userFacingMessageKo ?? "변경 결과를 확인하지 못했습니다. 새로고침 후 다시 확인하세요."
            }
        }
    }
}

struct WorkspaceSearchField: View {
    @Environment(\.colorScheme) private var scheme
    @Binding var text: String
    let prompt: String
    let submit: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(palette.fg3)
                .accessibilityHidden(true)
            TextField(prompt, text: $text)
                .textFieldStyle(.plain)
                .foregroundStyle(palette.fg)
                .autocorrectionDisabled()
                #if os(iOS)
                .textInputAutocapitalization(.never)
                #endif
                .focused($focused)
                .submitLabel(.search)
                .onSubmit(submit)
                .accessibilityLabel(prompt)
            if !text.isEmpty {
                Button { text = ""; focused = true } label: {
                    Image(systemName: "xmark")
                        .foregroundStyle(palette.fg3)
                        .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("검색어 지우기")
            }
        }
        .padding(.leading, AgentFlowSpace.u3)
        .padding(.trailing, text.isEmpty ? AgentFlowSpace.u3 : AgentFlowSpace.u1)
        .frame(minHeight: AgentFlowComponentSize.controlMd)
        .background(palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .strokeBorder(focused ? palette.fg3 : palette.line, lineWidth: focused ? AgentFlowBorder.focus : AgentFlowBorder.hairline)
        )
    }
}

struct ProjectChooser: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    @Environment(\.isHostReachableOnline) private var isHostReachableOnline
    let store: ProjectsStore
    let connection: ConnectionStore
    let selected: String?
    let home: Bool
    var allowsAll = true
    var initialAdding = false
    let choose: (ProjectSummary?) -> Void
    @State private var query = ""
    @State private var adding: Bool
    @State private var addingBusy = false
    @State private var registeredId: String?
    @State private var failure: String?

    init(
        store: ProjectsStore,
        connection: ConnectionStore,
        selected: String?,
        home: Bool,
        allowsAll: Bool = true,
        initialAdding: Bool = false,
        choose: @escaping (ProjectSummary?) -> Void
    ) {
        self.store = store
        self.connection = connection
        self.selected = selected
        self.home = home
        self.allowsAll = allowsAll
        self.initialAdding = initialAdding
        self.choose = choose
        _adding = State(initialValue: initialAdding)
    }

    static func canAddProject(
        connectionState: ConnectionState,
        isHostReachableOnline: Bool,
        isLoading: Bool
    ) -> Bool {
        connectionState.canEditWorkspaceOnline(isHostReachableOnline: isHostReachableOnline) && !isLoading
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let matches = ProjectDirectory.matches(store.state.projects, query: query)
        let searching = !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        let canAddProject = Self.canAddProject(
            connectionState: connection.state,
            isHostReachableOnline: isHostReachableOnline,
            isLoading: store.state.isLoading
        )
        NaraSheet(
            title: adding ? "프로젝트 추가" : (home ? "받는 곳" : "프로젝트 선택"),
            onClose: {
                if adding {
                    guard !addingBusy else { return }
                    adding = false
                } else {
                    dismiss()
                }
            },
            footerTitle: (!adding && canAddProject) ? "프로젝트 추가" : nil,
            onFooterAction: (!adding && canAddProject) ? {
                guard Self.canAddProject(
                    connectionState: connection.state,
                    isHostReachableOnline: isHostReachableOnline,
                    isLoading: store.state.isLoading
                ) else { return }
                adding = true
            } : nil
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                if adding {
                    AddProjectForm(
                        store: store,
                        connection: connection,
                        onRefresh: { store.send(.load) },
                        onOpen: { id in openProject(id) },
                        onBusyChange: { addingBusy = $0 }
                    )
                    .environment(\.isHostReachableOnline, isHostReachableOnline)
                } else {
                    WorkspaceSearchField(text: $query, prompt: "프로젝트 검색") {
                        if matches.count == 1 { select(matches.first) }
                    }
                    if connection.state.requiresRepair {
                        NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                            .accessibilityIdentifier("project-chooser-expired-note")
                    }
                    HStack {
                        Text("\(searching ? "검색 결과" : "프로젝트") \(matches.count)개")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .accessibilityAddTraits(.isHeader)
                        Spacer()
                        if store.state.isLoading {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }
                    if let message = failure ?? store.state.errorMessage {
                        NaraNote(
                            message: "프로젝트를 확인할 수 없어요",
                            reason: message,
                            tone: .failed,
                            actionTitle: "다시 불러오기",
                            onAction: {
                                failure = nil
                                store.send(.load)
                            }
                        )
                    }
                    if !searching {
                        if allowsAll { row(nil, palette: palette) }
                        let directory = ProjectDirectory(matches)
                        section("고정", directory.pinned, palette)
                        section("최근 대화", directory.recent, palette)
                        section("프로젝트", directory.other, palette)
                    } else if matches.isEmpty {
                        NaraNote(
                            message: "검색 결과가 없어요",
                            reason: "다른 이름이나 경로로 검색하세요.",
                            tone: .neutral,
                            actionTitle: "검색어 지우기",
                            onAction: { query = "" }
                        )
                    } else {
                        ForEach(matches) { project in row(project, palette: palette) }
                    }
                }
            }
            .padding(.bottom, AgentFlowSpace.u4)
        }
        .onChange(of: store.state.isLoading) { _, loading in
            guard !loading, let id = registeredId else { return }
            registeredId = nil
            if let added = store.state.projects.first(where: { $0.id == id }) { select(added) }
            else { failure = "등록한 프로젝트가 아직 목록에 없습니다. 목록을 다시 불러오세요." }
        }
        .onChange(of: connection.state.activeProfile?.id) { _, _ in dismiss() }
        .interactiveDismissDisabled(addingBusy)
        .presentationDetents([.fraction(0.8), .large])
    }

    @ViewBuilder private func section(_ title: String, _ projects: [ProjectSummary], _ palette: AgentFlowPalette) -> some View {
        if !projects.isEmpty {
            Text(title)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .padding(.top, AgentFlowSpace.u2)
                .accessibilityAddTraits(.isHeader)
            ForEach(projects) { project in row(project, palette: palette) }
        }
    }

    private func row(_ project: ProjectSummary?, palette: AgentFlowPalette) -> some View {
        let current = selected == project?.id
        return NaraRow(
            title: project?.name ?? (home ? UserFacingCopy.noProjectTitle : "모든 프로젝트"),
            subtitle: project?.path.isEmpty == false ? project?.path : nil,
            trailingText: current ? "선택됨" : nil,
            state: current ? .selected : .normal,
            action: { select(project) }
        ) {
            Image(systemName: project == nil ? "bubble.left" : project?.pinned == true ? "pin" : "folder")
                .foregroundStyle(current ? palette.fg : palette.fg3)
                .accessibilityHidden(true)
        }
        .accessibilityAddTraits(current ? .isSelected : [])
        .accessibilityIdentifier("project-choice-\(project?.id ?? "all")")
        .id(project?.id ?? "")
    }

    private func openProject(_ id: String) {
        adding = false
        query = ""
        if let added = store.state.projects.first(where: { $0.id == id }) {
            registeredId = nil
            select(added)
        } else {
            registeredId = id
            if !store.state.isLoading {
                store.send(.load)
            }
        }
    }

    private func select(_ project: ProjectSummary?) {
        guard connection.state.activeProfile != nil, registeredId == nil, allowsAll || project != nil else { return }
        if let project, !store.state.projects.contains(where: { $0.id == project.id }) { return }
        choose(project)
        dismiss()
    }
}

struct AddProjectForm: View {
    private enum PendingAction: Equatable {
        case empty
        case localFolder
    }

    private struct ExistingProjectCheck {
        let request: WorkspaceRequest
        let name: String
        let parentDir: String?
    }

    @Environment(\.colorScheme) private var scheme
    @Environment(\.isHostReachableOnline) private var isHostReachableOnline
    let store: ProjectsStore
    let connection: ConnectionStore
    let onRefresh: () -> Void
    let onOpen: (String) -> Void
    let onBusyChange: (Bool) -> Void

    init(
        store: ProjectsStore,
        connection: ConnectionStore,
        onRefresh: @escaping () -> Void,
        onOpen: @escaping (String) -> Void,
        initialName: String = "",
        onBusyChange: @escaping (Bool) -> Void = { _ in }
    ) {
        self.store = store
        self.connection = connection
        self.onRefresh = onRefresh
        self.onOpen = onOpen
        self.onBusyChange = onBusyChange
        _name = State(initialValue: initialName)
    }

    private enum AddProjectFocus: Hashable {
        case name
        case parentDir
        case path
    }

    @State private var name = ""
    @State private var parentDir = ""
    @State private var showingParentDir = false
    @State private var selectedMode: ProjectMode = .coding
    @State private var path = ""
    @State private var activeAction: PendingAction?
    @State private var created: WorkspaceClient.CreatedEmptyProject?
    @State private var emptyFailure: String?
    @State private var localFailure: String?
    @State private var checkingExisting: ExistingProjectCheck?
    @State private var existingProject: ProjectSummary?
    @FocusState private var focusedField: AddProjectFocus?

    static func canSubmitProjectAdd(
        connectionState: ConnectionState,
        isHostReachableOnline: Bool,
        busy: Bool = false,
        hasCreated: Bool = false
    ) -> Bool {
        !busy && !hasCreated && connectionState.canEditWorkspaceOnline(isHostReachableOnline: isHostReachableOnline)
    }

    private var canEditOnline: Bool {
        connection.state.canEditWorkspaceOnline(isHostReachableOnline: isHostReachableOnline)
    }

    private var canSubmit: Bool {
        Self.canSubmitProjectAdd(
            connectionState: connection.state,
            isHostReachableOnline: isHostReachableOnline,
            busy: busy,
            hasCreated: created != nil
        )
    }

    private var busy: Bool { activeAction != nil }
    private var isInputLocked: Bool { busy || created != nil }
    private var trimmedName: String { name.trimmingCharacters(in: .whitespacesAndNewlines) }
    private var trimmedParentDir: String? {
        let value = parentDir.trimmingCharacters(in: .whitespacesAndNewlines)
        return value.isEmpty ? nil : value
    }
    private var trimmedPath: String { path.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var cannotEditReason: String {
        if connection.state.activeProfile == nil {
            return "연결된 Desk가 없어요. 기기를 먼저 연결해 주세요."
        }
        if connection.state.activeProfile?.scope != .standard {
            return "보기 전용으로 연결된 기기에서는 프로젝트를 추가할 수 없어요."
        }
        if connection.state.requiresRepair {
            return "연결 인증을 다시 확인한 뒤 시도해 주세요."
        }
        return "Desk와 연결이 끊어졌어요. 연결되면 다시 시도해 주세요."
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            if connection.state.requiresRepair {
                NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                    .accessibilityIdentifier("add-project-expired-note")
            } else if !canEditOnline {
                InlineNotice(
                    tone: .needs,
                    icon: "exclamationmark.triangle",
                    title: "지금은 프로젝트를 추가할 수 없어요",
                    detail: cannotEditReason
                )
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("빈 프로젝트")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                TextField("예: 우리 동네 지도", text: SafeTextInput.binding($name, isLocked: isInputLocked))
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .submitLabel(.done)
                    .focused($focusedField, equals: .name)
                    .safeTextInputLocked(isInputLocked, isFocused: focusedField == .name) {
                        focusedField = nil
                    }
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityLabel("이름")
                    .accessibilityIdentifier("empty-project-name-input")
                if store.state.serverCapabilities.supportsProjectsModes {
                    Picker("용도", selection: $selectedMode) {
                        Text(ProjectMode.coding.labelKo).tag(ProjectMode.coding)
                        Text(ProjectMode.general.labelKo).tag(ProjectMode.general)
                    }
                    .pickerStyle(.segmented)
                    .disabled(isInputLocked)
                    .accessibilityLabel("프로젝트 용도")
                    .accessibilityIdentifier("empty-project-mode-picker")
                }
                DisclosureGroup("저장 위치 직접 정하기", isExpanded: $showingParentDir) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        TextField("절대 경로 (비우면 기본 폴더)", text: SafeTextInput.binding($parentDir, isLocked: isInputLocked), axis: .vertical)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .urlInputTraits()
                            .focused($focusedField, equals: .parentDir)
                            .safeTextInputLocked(isInputLocked, isFocused: focusedField == .parentDir) {
                                focusedField = nil
                            }
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .accessibilityLabel("저장 위치")
                            .accessibilityIdentifier("empty-project-parent-input")
                        Text("비우면 Desk의 홈 폴더 아래 AgentFlow 폴더에 만들어요.")
                            .font(.footnote)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if created == nil {
                    Button(action: createEmptyProject) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            if activeAction == .empty {
                                ProgressView().controlSize(.small)
                            }
                            Text("빈 프로젝트 만들기")
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(!canSubmit || trimmedName.isEmpty)
                    .accessibilityIdentifier("empty-project-create-button")
                } else if let created {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        InlineNotice(
                            tone: .done,
                            icon: "checkmark.circle",
                            title: "빈 프로젝트를 만들었어요",
                            detail: created.path
                        )
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("empty-project-created-notice")
                        Button("프로젝트 열기") {
                            onOpen(created.id)
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle())
                        .accessibilityIdentifier("empty-project-open-button")
                    }
                }
                if checkingExisting != nil {
                    HStack(spacing: AgentFlowSpace.u2) {
                        ProgressView().controlSize(.small)
                        Text("목록에 이미 생겼는지 확인하는 중이에요.")
                            .font(.footnote)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if let existingProject {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        InlineNotice(
                            tone: .needs,
                            icon: "folder",
                            title: "이미 목록에 있는 프로젝트예요",
                            detail: existingProject.path
                        )
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("empty-project-existing-notice")
                        Button("기존 프로젝트 열기") {
                            onOpen(existingProject.id)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("empty-project-open-existing-button")
                    }
                }
                if let emptyFailure {
                    RefusalNoticeBanner(title: "빈 프로젝트를 만들지 못했어요", detail: emptyFailure)
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("empty-project-error-banner")
                }
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Text("가진 것에서 시작")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                Text("이 컴퓨터의 폴더")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                TextField("저장소 절대 경로", text: SafeTextInput.binding($path, isLocked: isInputLocked), axis: .vertical)
                    .font(AgentFlowFont.body)
                    .foregroundStyle(palette.fg)
                    .urlInputTraits()
                    .focused($focusedField, equals: .path)
                    .safeTextInputLocked(isInputLocked, isFocused: focusedField == .path) {
                        focusedField = nil
                    }
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityLabel("컴퓨터의 폴더 경로")
                    .accessibilityIdentifier("local-project-path-input")
                Text("폴더는 컴퓨터에 있어요. 휴대폰에서는 경로를 적어 주세요. 폴더 이름을 프로젝트 이름으로 사용하고, 필요하면 저장소에 실행 도구를 설치해요.")
                    .font(.footnote)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                Button(action: register) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        if activeAction == .localFolder {
                            ProgressView().controlSize(.small)
                        }
                        Text("이 폴더 추가")
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!canSubmit || !trimmedPath.hasPrefix("/"))
                .accessibilityIdentifier("local-project-add-button")
                if let localFailure {
                    RefusalNoticeBanner(title: "등록을 확인하지 못했습니다", detail: localFailure)
                }
            }
        }
        .interactiveDismissDisabled(busy)
        .onChange(of: busy) { _, isBusy in
            onBusyChange(isBusy)
        }
        .onDisappear {
            onBusyChange(false)
        }
        .onChange(of: name) { _, _ in
            checkingExisting = nil
            existingProject = nil
        }
        .onChange(of: parentDir) { _, _ in
            checkingExisting = nil
            existingProject = nil
        }
        .onChange(of: store.state.isLoading) { _, loading in
            guard !loading, created == nil, let check = checkingExisting else { return }
            checkingExisting = nil
            guard check.request.accepts(connection) else { return }
            if store.state.errorMessage != nil {
                emptyFailure = "같은 이름의 폴더가 이미 있어요. 목록을 다시 불러오지 못했어요. 연결을 확인한 뒤 다시 시도해 주세요."
            } else if let matched = ProjectDirectory.matchingEmptyProject(
                store.state.projects,
                name: check.name,
                parentDir: check.parentDir
            ) {
                existingProject = matched
                emptyFailure = nil
            } else {
                emptyFailure = "같은 이름의 폴더가 이미 있어요. 목록을 다시 불러왔지만 등록된 프로젝트는 찾지 못했어요. 다른 이름을 써 주세요."
            }
        }
        .onChange(of: DirectoryScope(connection.state)) { _, _ in
            checkingExisting = nil
            created = nil
            existingProject = nil
            emptyFailure = nil
            localFailure = nil
            selectedMode = .coding
        }
    }

    private func createEmptyProject() {
        guard canSubmit, let workspace = connection.state.workspace else { return }
        let submittedName = trimmedName
        guard !submittedName.isEmpty else { return }
        let submittedParent = trimmedParentDir
        let submittedMode: ProjectMode? = store.state.serverCapabilities.supportsProjectsModes ? selectedMode : nil
        let request = WorkspaceRequest(connection.state)
        focusedField = nil
        activeAction = .empty
        emptyFailure = nil
        existingProject = nil
        checkingExisting = nil
        Task {
            defer { activeAction = nil }
            do {
                let result = try await workspace.createEmpty(
                    name: submittedName,
                    parentDir: submittedParent,
                    projectMode: submittedMode
                )
                guard request.accepts(connection) else { return }
                created = result
                onRefresh()
            } catch {
                guard request.accepts(connection, error: error) else { return }
                emptyFailure = WorkspaceClient.emptyProjectErrorMessage(for: error)
                if WorkspaceClient.isProjectFolderExists(error) {
                    checkingExisting = ExistingProjectCheck(
                        request: request,
                        name: submittedName,
                        parentDir: submittedParent
                    )
                    existingProject = nil
                    onRefresh()
                }
            }
        }
    }

    private func register() {
        guard canSubmit, let workspace = connection.state.workspace else { return }
        let value = trimmedPath
        let request = WorkspaceRequest(connection.state)
        focusedField = nil
        activeAction = .localFolder
        localFailure = nil
        Task {
            defer { activeAction = nil }
            do {
                let id = try await workspace.register(path: value)
                if request.accepts(connection) { onOpen(id) }
            } catch {
                guard request.accepts(connection, error: error) else { return }
                localFailure = (error as? DomainError)?.userFacingMessageKo ?? "연결 상태와 프로젝트 목록을 확인하세요."
            }
        }
    }
}
