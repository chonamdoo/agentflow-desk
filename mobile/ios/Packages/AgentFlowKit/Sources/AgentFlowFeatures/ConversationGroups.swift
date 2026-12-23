import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ConversationGroup: Identifiable, Equatable {
    enum Kind: String, CaseIterable {
        case needsYou
        case running

        var label: String {
            switch self {
            case .needsYou: "확인 필요"
            case .running: "진행 중"
            }
        }

        var tone: StatusTone {
            switch self {
            case .needsYou: .needs
            case .running: .running
            }
        }
    }

    struct Row: Identifiable, Equatable {
        let project: ProjectSummary
        let session: ProjectSessionSummary
        let note: String

        var id: String { session.id }
    }

    let kind: Kind
    let rows: [Row]

    var id: Kind { kind }

    static func groups(
        _ projects: [ProjectSummary], notifications: [NotificationItem], approvals: [ApprovalRequest]
    ) -> [ConversationGroup] {
        let asked = notifications.filter(\.needsYou).compactMap { item in
            item.sessionId.map { (session: $0, title: item.title, at: item.createdAt ?? .distantPast) }
        }
        let tools = approvals.filter { $0.source == .sessionTool }.map {
            (session: $0.runId, title: $0.title, at: $0.createdAt)
        }
        let requests = Dictionary(grouping: asked + tools, by: { $0.session }).compactMapValues { waiting in
            waiting.max { $0.at < $1.at }?.title
        }
        var rows: [Kind: [Row]] = [:]
        for conversation in WorkspaceMatches.recentConversations(projects) {
            let session = conversation.session
            func add(_ kind: Kind, _ note: String) {
                rows[kind, default: []].append(Row(project: conversation.project, session: session, note: note))
            }
            if let request = requests[session.id] {
                add(.needsYou, request)
            } else if session.statusTone == .needs {
                add(.needsYou, Kind.needsYou.label)
            } else if session.isActiveTurn {
                add(.running, session.statusLabelKo)
            }
        }
        return Kind.allCases.compactMap { kind in rows[kind].map { ConversationGroup(kind: kind, rows: $0) } }
    }
}

extension AppStores {
    func reloadConversationRequests() {
        notifications.send(.load)
        if !inbox.state.isLoading { inbox.send(.load) }
    }
}

struct ConversationGroupsView: View {
    let groups: [ConversationGroup]
    let open: (ConversationGroup.Row) -> Void

    var body: some View {
        ForEach(groups) { group in
            ConversationGroupSection(group: group, open: open)
        }
    }
}

private struct ConversationGroupSection: View {
    @Environment(\.colorScheme) private var colorScheme
    private static let collapsedRows = 5
    let group: ConversationGroup
    let open: (ConversationGroup.Row) -> Void
    @State private var expanded = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let visible = expanded ? group.rows : Array(group.rows.prefix(Self.collapsedRows))
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "\(group.kind.label) \(group.rows.count)")
            AgentFlowGroupedBox {
                ForEach(visible) { row in
                    if row.id != visible.first?.id { AgentFlowGroupedRowDivider() }
                    Button { open(row) } label: { label(row, palette: palette) }
                        .buttonStyle(TactileCardButtonStyle())
                        .accessibilityIdentifier("conversation-row-\(row.id)")
                }
            }
            if group.rows.count > Self.collapsedRows {
                Button(expanded ? "접기" : "\(group.rows.count - Self.collapsedRows)개 더 보기") { expanded.toggle() }
                    .font(AgentFlowFont.ui.weight(.medium))
                    .foregroundStyle(palette.accent)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .accessibilityIdentifier("conversation-group-more-\(group.kind.rawValue)")
            }
        }
    }

    private func label(_ row: ConversationGroup.Row, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u3) {
            Circle()
                .fill(palette.color(for: group.kind.tone))
                .frame(width: AgentFlowSpace.u2, height: AgentFlowSpace.u2)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(row.session.title.isEmpty ? "제목 없는 대화" : row.session.title)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Text("\(row.project.name) · \(row.note)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg2)
            }
            .lineLimit(1)
            Spacer(minLength: 0)
            Image(systemName: "chevron.right")
                .font(.system(size: AgentFlowTypeSize.xxxs, weight: .semibold))
                .foregroundStyle(palette.fg4)
                .accessibilityHidden(true)
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u2)
        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton, alignment: .leading)
        .contentShape(Rectangle())
    }
}
