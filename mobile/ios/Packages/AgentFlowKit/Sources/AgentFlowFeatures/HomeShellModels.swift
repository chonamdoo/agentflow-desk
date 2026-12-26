import AgentFlowDomain
import Foundation

public enum HomeGreeting {
    public static func greeting(for date: Date = Date(), calendar: Calendar = .current) -> String {
        let hour = calendar.component(.hour, from: date)
        switch hour {
        case 5..<12:
            return "좋은 아침이에요"
        case 12..<18:
            return "좋은 오후예요"
        default:
            return "즐거운 저녁이에요"
        }
    }
}

public enum HomeConnectionPillAction: Sendable, Equatable {
    case pair
    case openConfirmations
    case openSettings
}

public struct HomeConnectionPillState: Sendable, Equatable {
    public let title: String
    public let tone: StatusTone
    public let action: HomeConnectionPillAction
    public let accessibilityLabel: String

    public init(
        title: String,
        tone: StatusTone,
        action: HomeConnectionPillAction,
        accessibilityLabel: String
    ) {
        self.title = title
        self.tone = tone
        self.action = action
        self.accessibilityLabel = accessibilityLabel
    }

    public static func resolve(
        isConnected: Bool,
        pendingConfirmations: Int,
        requiresRepair: Bool = false,
        isUnreachable: Bool = false
    ) -> HomeConnectionPillState {
        if !isConnected {
            return HomeConnectionPillState(
                title: "기기 연결",
                tone: .idle,
                action: .pair,
                accessibilityLabel: "기기 연결"
            )
        }
        if requiresRepair {
            return HomeConnectionPillState(
                title: "다시 연결 필요",
                tone: .failed,
                action: .pair,
                accessibilityLabel: "인증이 만료되어 다시 연결이 필요합니다"
            )
        }
        if isUnreachable {
            return HomeConnectionPillState(
                title: "연결 확인 필요",
                tone: .needs,
                action: .openSettings,
                accessibilityLabel: "Nara 연결 확인 필요, 설정 열기"
            )
        }
        if pendingConfirmations > 0 {
            return HomeConnectionPillState(
                title: "확인 \(pendingConfirmations)",
                tone: .needs,
                action: .openConfirmations,
                accessibilityLabel: "확인 필요 \(pendingConfirmations)건"
            )
        }
        return HomeConnectionPillState(
            title: "Nara 연결됨",
            tone: .done,
            action: .openSettings,
            accessibilityLabel: "Nara 연결됨, 설정 열기"
        )
    }

    public static func resolveIdleBanner(isConnected: Bool, pendingConfirmations: Int) -> HomeConnectionPillState? {
        if !isConnected {
            return HomeConnectionPillState(
                title: "연결된 Nara 없음 · 기기 연결",
                tone: .idle,
                action: .pair,
                accessibilityLabel: "연결된 Nara 없음, 기기 연결"
            )
        }
        if pendingConfirmations > 0 {
            return HomeConnectionPillState(
                title: "확인 필요 \(pendingConfirmations)건",
                tone: .needs,
                action: .openConfirmations,
                accessibilityLabel: "확인 필요 \(pendingConfirmations)건 보기"
            )
        }
        return nil
    }
}

public struct HomeComposerQuickAction: Identifiable, Sendable, Equatable {
    public enum Destination: Sendable, Equatable {
        case openMaterials
        case openBots
        case chooseProject
        case fillPrompt(String)
        case openConfirmations
        case openProjects
        case openPair
    }

    public let id: String
    public let title: String
    public let systemImage: String
    public let destination: Destination

    public init(id: String, title: String, systemImage: String, destination: Destination) {
        self.id = id
        self.title = title
        self.systemImage = systemImage
        self.destination = destination
    }
}

public enum HomeStartCopy {
    public static let title = "무엇을 도와드릴까요?"
    public static let subtitle = "한 줄의 메모부터 함께 시작해요."
    public static let editBeforeSendHint = "보내기 전에 내용을 고칠 수 있어요."
    public static let loadingTitle = "이전 대화를 불러오고 있어요."

    static func recipientTitle(_ state: OrchestratorState) -> String {
        if state.needsTargetReselection { return "받는 곳 · 다시 선택" }
        let name = state.selectedProjectName?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let name, !name.isEmpty else { return "받는 곳 · 프로젝트 선택" }
        return "받는 곳 · " + name
    }
}

public struct HomeStarterItem: Identifiable, Sendable, Equatable {
    public enum Action: Sendable, Equatable {
        case fillPrompt(String)
        case openProjectPicker
    }

    public enum IconTone: Sendable, Equatable {
        case neutral
        case accent
        case done
        case running
        case ember
    }

    public let id: String
    public let title: String
    public let systemImage: String
    public let trailingSystemImage: String
    public let iconTone: IconTone
    public let action: Action

    public init(
        id: String,
        title: String,
        systemImage: String,
        trailingSystemImage: String,
        iconTone: IconTone = .accent,
        action: Action
    ) {
        self.id = id
        self.title = title
        self.systemImage = systemImage
        self.trailingSystemImage = trailingSystemImage
        self.iconTone = iconTone
        self.action = action
    }

    public static let defaultItems: [HomeStarterItem] = [
        HomeStarterItem(
            id: "polish-writing",
            title: "글 다듬기",
            systemImage: "square.and.pencil",
            trailingSystemImage: "arrow.up.right",
            iconTone: .accent,
            action: .fillPrompt("아래 초안을 읽는 사람이 바로 이해할 수 있게 문장을 다듬어 줘.")
        ),
        HomeStarterItem(
            id: "organize-todos",
            title: "할 일 정리하기",
            systemImage: "checklist",
            trailingSystemImage: "arrow.up.right",
            iconTone: .done,
            action: .fillPrompt("아래 메모에서 해야 할 일을 순서와 우선순위로 정리해 줘.")
        ),
        HomeStarterItem(
            id: "continue-project",
            title: "프로젝트 이어가기",
            systemImage: "folder",
            trailingSystemImage: "chevron.right",
            iconTone: .neutral,
            action: .openProjectPicker
        )
    ]
}

public enum ComposerFooterStyle: Sendable, Equatable {
    case workspace
    case status

    public var systemImage: String {
        switch self {
        case .workspace:
            return "folder"
        case .status:
            return "info.circle"
        }
    }

    public var accessibilityIdentifier: String {
        switch self {
        case .workspace:
            return "room-workspace-footer"
        case .status:
            return "home-composer-footer"
        }
    }

    public func accessibilityLabel(for cleanFooter: String) -> String {
        switch self {
        case .workspace:
            return "작업 폴더 \(cleanFooter)"
        case .status:
            return cleanFooter
        }
    }
}

public enum TargetSheetDismissPolicy {
    public static func shouldFocusComposer(didSelectTarget: Bool) -> Bool {
        didSelectTarget
    }
}

public enum HomeComposerStateHelper {
    public static let placeholder = "메시지나 작업을 입력하세요"

    private static func mentionQuery(in text: String) -> String? {
        guard let at = text.lastIndex(of: "@"),
              let query = RoomMentionParser.activeQuery(in: String(text[at...])),
              !trimmedPrompt(text).hasPrefix("/") else { return nil }
        func boundary(_ ch: Character) -> Bool {
            ch.isWhitespace || "([\"'“‘「『".contains(ch)
        }
        let prefix = text[..<at]
        if let last = prefix.last, !boundary(last) { return nil }
        var rest = prefix
        while let start = rest.firstIndex(where: { $0 == "@" || $0 == "`" }) {
            if rest[start] == "@" {
                if start == prefix.startIndex || boundary(prefix[prefix.index(before: start)]) { return nil }
                rest = rest[rest.index(after: start)...]
                continue
            }
            let delimiter = rest[start...].hasPrefix("```") ? "```" : "`"
            let body = rest[start...].dropFirst(delimiter.count)
            guard let end = body.range(of: delimiter) else { return nil }
            rest = body[end.upperBound...]
        }
        let precedingToken = prefix.suffix(from: prefix.lastIndex(where: { $0.isWhitespace }) ?? prefix.startIndex)
        guard !["http://", "https://", "mailto:"].contains(where: { precedingToken.contains($0) }) else { return nil }
        return query
    }

    static func mentionDraft(_ candidate: RoomMentionParser.MentionCandidate, in text: String) -> String {
        guard let at = text.lastIndex(of: "@") else { return text }
        return String(text[..<at]) + RoomMentionParser.applyMention(token: candidate.slug, to: String(text[at...]))
    }

    static func botMentions(
        _ state: OrchestratorState,
        roster: BotsState,
        canSubmit: Bool
    ) -> [RoomMentionParser.MentionCandidate] {
        let text = state.composerText
        guard canSubmit, !state.isSending, !state.needsTargetReselection,
              state.selectedProjectId == nil, state.attachedMaterial == nil,
              let query = mentionQuery(in: text) else { return [] }
        return matchingBots(roster, query: query)
    }

    static func pickedBotUnavailable(_ state: OrchestratorState, roster: BotsState?, hostMode: HostMode?) -> Bool {
        guard state.selectedProjectId == nil, parseHomeProjectDirective(state.composerText) == nil,
              let selected = state.pickedHomeBot,
              RoomMentionParser.containsMention(slug: selected.slug, in: state.composerText) else { return false }
        guard let roster, !MobileBotActionGate.isHostBlocked(hostMode) else { return true }
        return !matchingBots(roster, query: selected.slug).contains {
            $0.botId == selected.botId && $0.slug == selected.slug
        }
    }

    private static func matchingBots(_ roster: BotsState, query: String) -> [RoomMentionParser.MentionCandidate] {
        guard !roster.isLoading, roster.errorMessage == nil else { return [] }
        let active = roster.bots.filter { $0.serverState == "active" }
        var owners: [String: Set<String>] = [:]
        for bot in active {
            for name in [bot.slug, bot.displayName] {
                let key = name.filter { !$0.isWhitespace }.lowercased()
                owners[key, default: []].insert(bot.id)
            }
        }
        let term = query.lowercased()
        var seen = Set<String>()
        return active.compactMap { bot in
            let slug = bot.slug.lowercased()
            guard !slug.isEmpty, !slug.contains("@"), !trimmedPrompt(bot.id).isEmpty,
                  owners[slug]?.count == 1, seen.insert(bot.id).inserted,
                  !roster.deletingBotIds.contains(bot.id), !roster.botToggleBusyIds.contains(bot.id),
                  term.isEmpty || slug.contains(term) || bot.displayName.filter({ !$0.isWhitespace }).lowercased().contains(term)
            else { return nil }
            return .init(botId: bot.id, slug: bot.slug, displayName: bot.displayName)
        }
    }

    static func targetTitle(_ state: OrchestratorState) -> String? {
        if state.needsTargetReselection { return "받는 곳 다시 선택" }
        guard let id = state.selectedProjectId else { return nil }
        return state.selectedProjectName ?? id
    }

    public static func trimmedPrompt(_ rawText: String) -> String {
        rawText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    public static func canSend(
        text: String,
        attachments: [ChatAttachmentDraft] = [],
        isConnected: Bool,
        isSending: Bool
    ) -> Bool {
        isConnected && !isSending && (!trimmedPrompt(text).isEmpty || !attachments.isEmpty)
    }

    public static func allowsHomeAttachments(
        selectedProjectId: String?,
        composerText: String,
        attachments: [ChatAttachmentDraft]
    ) -> Bool {
        let hasProject = selectedProjectId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false
        let hasDirective = !hasProject && parseHomeProjectDirective(composerText) != nil
        return (!hasProject && !hasDirective) || !attachments.isEmpty
    }

    public static func footerStyle(
        selectedProjectName: String?,
        hasDirective: Bool,
        needsTarget: Bool,
        estopActive: Bool,
        canEditWorkspace: Bool
    ) -> ComposerFooterStyle {
        guard !needsTarget, !estopActive, canEditWorkspace else {
            return .status
        }
        if let selectedProjectName,
           !selectedProjectName.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return .workspace
        }
        return hasDirective ? .workspace : .status
    }

    public static func footerAccessibilityLabel(
        footerText: String,
        selectedProjectName: String?,
        hasDirective: Bool,
        needsTarget: Bool,
        estopActive: Bool,
        canEditWorkspace: Bool
    ) -> String {
        let clean = footerText.trimmingCharacters(in: .whitespacesAndNewlines)
        let style = footerStyle(
            selectedProjectName: selectedProjectName,
            hasDirective: hasDirective,
            needsTarget: needsTarget,
            estopActive: estopActive,
            canEditWorkspace: canEditWorkspace
        )
        return style.accessibilityLabel(for: clean)
    }

    public static func quickActions(isConnected: Bool) -> [HomeComposerQuickAction] {
        guard isConnected else {
            return [
                HomeComposerQuickAction(
                    id: "pair-device",
                    title: "기기 연결",
                    systemImage: "qrcode",
                    destination: .openPair
                ),
                HomeComposerQuickAction(
                    id: "open-projects",
                    title: "프로젝트 보기",
                    systemImage: "folder",
                    destination: .openProjects
                )
            ]
        }
        return [
            HomeComposerQuickAction(
                id: "home-tool-bots",
                title: AppTab.bots.navigationTitle,
                systemImage: "bubble.left.and.bubble.right",
                destination: .openBots
            ),
            HomeComposerQuickAction(
                id: "home-tool-choose-project",
                title: "프로젝트에서 시작",
                systemImage: "folder",
                destination: .chooseProject
            ),
            HomeComposerQuickAction(
                id: "today-summary",
                title: "오늘 상황 요약",
                systemImage: "sparkles",
                destination: .fillPrompt("오늘 진행 중인 작업과 확인 필요한 항목을 요약해 주세요")
            ),
            HomeComposerQuickAction(
                id: "active-work",
                title: "진행 중 작업 묻기",
                systemImage: "bolt.horizontal",
                destination: .fillPrompt("지금 진행 중인 작업 상태를 알려 주세요")
            ),
            HomeComposerQuickAction(
                id: "open-confirmations",
                title: "확인 목록 보기",
                systemImage: "checkmark.shield",
                destination: .openConfirmations
            ),
            HomeComposerQuickAction(
                id: "open-projects",
                title: "프로젝트 보기",
                systemImage: "folder",
                destination: .openProjects
            )
        ]
    }
}

public enum HomeQuickAccessAction: String, CaseIterable, Sendable, Equatable, Hashable {
    case compose
    case recent
    case workflow
    case connections
    case changes
    case diagnostics
    case newTask
    case search
    case bots
    case approvals
    case schedules
    case usage
    case projects
    case qa
    case notifications
    case halt
    case settings
    case pair
}

public struct HomeQuickAccessItem: Identifiable, Sendable, Equatable {
    public let id: HomeQuickAccessAction
    public let title: String
    public let subtitle: String
    public let systemImage: String
    public let badgeText: String?
    public let badgeTone: StatusTone?

    public init(
        id: HomeQuickAccessAction,
        title: String,
        subtitle: String,
        systemImage: String,
        badgeText: String? = nil,
        badgeTone: StatusTone? = nil
    ) {
        self.id = id
        self.title = title
        self.subtitle = subtitle
        self.systemImage = systemImage
        self.badgeText = badgeText
        self.badgeTone = badgeTone
    }

    static let navigation: [HomeQuickAccessAction] = [.recent, .projects, .bots, .approvals]
    static let tools: [HomeQuickAccessAction] = [.workflow, .schedules, .connections, .changes, .diagnostics, .newTask]

    public static func items(
        unreadCount: Int,
        qaPendingCount: Int,
        estopActive: Bool,
        activeHostLabel: String?
    ) -> [HomeQuickAccessItem] {
        [
            HomeQuickAccessItem(
                id: .recent,
                title: "최근 대화",
                subtitle: "최근에 열린 프로젝트 대화",
                systemImage: "clock.arrow.circlepath"
            ),
            HomeQuickAccessItem(
                id: .projects,
                title: UserFacingCopy.projectsTitle,
                subtitle: "작업 · PR 변경 내용",
                systemImage: "folder"
            ),
            HomeQuickAccessItem(
                id: .bots,
                title: AppTab.bots.navigationTitle,
                subtitle: "봇과 그룹 대화 열기",
                systemImage: "bubble.left.and.bubble.right"
            ),
            HomeQuickAccessItem(
                id: .approvals,
                title: "확인함",
                subtitle: "실행 전 확인할 요청",
                systemImage: "checkmark.circle"
            ),
            HomeQuickAccessItem(
                id: .workflow,
                title: "작업 흐름",
                subtitle: "작업 흐름과 에이전트",
                systemImage: "point.3.connected.trianglepath.dotted"
            ),
            HomeQuickAccessItem(
                id: .schedules,
                title: "일정",
                subtitle: "예약 작업 확인",
                systemImage: "calendar"
            ),
            HomeQuickAccessItem(
                id: .connections,
                title: "연결 · 채널",
                subtitle: "연결된 도구와 채널 확인",
                systemImage: "link"
            ),
            HomeQuickAccessItem(
                id: .changes,
                title: "Diff · PR",
                subtitle: "프로젝트 작업과 변경 내용",
                systemImage: "arrow.triangle.branch"
            ),
            HomeQuickAccessItem(
                id: .diagnostics,
                title: "운영 점검",
                subtitle: "운영 상태 확인",
                systemImage: "waveform.path.ecg"
            ),
            HomeQuickAccessItem(
                id: .newTask,
                title: "새 작업",
                subtitle: "프로젝트에서 새 작업 시작",
                systemImage: "plus.square"
            ),
            HomeQuickAccessItem(
                id: .qa,
                title: "모바일 QA",
                subtitle: qaPendingCount > 0 ? "승인 대기 \(qaPendingCount)건" : "요청 조회 · 결과 확인",
                systemImage: "checkmark.shield",
                badgeText: qaPendingCount > 0 ? "\(qaPendingCount)" : nil,
                badgeTone: qaPendingCount > 0 ? .needs : nil
            ),
            HomeQuickAccessItem(
                id: .notifications,
                title: "알림함",
                subtitle: unreadCount > 0 ? "안 읽은 알림 \(unreadCount)건" : "최근 알림",
                systemImage: "bell",
                badgeText: unreadCount > 0 ? "\(unreadCount)" : nil,
                badgeTone: unreadCount > 0 ? .running : nil
            ),
            HomeQuickAccessItem(
                id: .halt,
                title: UserFacingCopy.globalHaltLabel,
                subtitle: estopActive ? "모든 봇 실행이 정지되었습니다" : "비상 정지 및 해제",
                systemImage: "stop.circle",
                badgeText: estopActive ? "멈춤 중" : nil,
                badgeTone: estopActive ? .failed : nil
            ),
            HomeQuickAccessItem(
                id: .usage,
                title: "내 사용량",
                subtitle: "모델별 사용량 확인",
                systemImage: "chart.bar"
            ),
            HomeQuickAccessItem(
                id: .settings,
                title: "설정",
                subtitle: "이 기기 · 연결 호스트 · 권한",
                systemImage: "gearshape"
            ),
            HomeQuickAccessItem(
                id: .pair,
                title: "기기 연결",
                subtitle: activeHostLabel.map { "\($0) 연결됨 · 다시 연결" } ?? "QR 또는 연결 주소로 Nara 연결",
                systemImage: "qrcode"
            )
        ]
    }
}

enum RootShellVisibility: Equatable {
    case tabs
    case botsBack
    case hidden
}
