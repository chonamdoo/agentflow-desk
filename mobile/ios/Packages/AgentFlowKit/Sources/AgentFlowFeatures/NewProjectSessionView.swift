import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Observation
import SwiftUI

public protocol NewProjectSessionClient: Sendable {
    func starterIssuesSupported() async throws -> Bool
    func fetchStarterIssues(projectId: String, limit: Int) async throws -> StarterIssuesListResult
    func revalidateForSend(
        ref: StarterIssueRef,
        draftText: String,
        attachmentCount: Int
    ) async -> StarterPreSendDecision
    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String
    ) async throws -> ProjectSessionSummary
    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String]
    ) async throws -> ProjectSessionSummary
    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?
    ) async throws -> ProjectSessionSummary
    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?,
        issue: SessionIssueLink?,
        workKey: String?
    ) async throws -> ProjectSessionSummary
}

public extension NewProjectSessionClient {
    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String]
    ) async throws -> ProjectSessionSummary {
        try await createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?
    ) async throws -> ProjectSessionSummary {
        try await createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?,
        issue: SessionIssueLink?,
        workKey: String?
    ) async throws -> ProjectSessionSummary {
        try await createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds,
            provider: provider,
            accountId: accountId
        )
    }
}

struct LiveNewProjectSessionClient: NewProjectSessionClient {
    let workspace: WorkspaceClient
    let starterRepo: LiveStarterIssuesRepository

    init(workspace: WorkspaceClient) {
        self.workspace = workspace
        self.starterRepo = workspace.starterIssuesRepository()
    }

    func starterIssuesSupported() async throws -> Bool {
        try await workspace.starterIssuesSupported()
    }

    func fetchStarterIssues(projectId: String, limit: Int) async throws -> StarterIssuesListResult {
        try await starterRepo.fetchStarterIssues(projectId: projectId, limit: limit)
    }

    func revalidateForSend(
        ref: StarterIssueRef,
        draftText: String,
        attachmentCount: Int
    ) async -> StarterPreSendDecision {
        await starterRepo.revalidateForSend(
            ref: ref,
            draftText: draftText,
            attachmentCount: attachmentCount
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String
    ) async throws -> ProjectSessionSummary {
        try await workspace.createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String]
    ) async throws -> ProjectSessionSummary {
        try await workspace.createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?
    ) async throws -> ProjectSessionSummary {
        try await workspace.createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds,
            provider: provider,
            accountId: accountId
        )
    }

    func createGeneralSession(
        projectId: String,
        prompt: String,
        attachments: [ChatAttachmentDraft],
        requestId: String,
        quoteRefs: [QuoteRef],
        excludeMemoryIds: [String],
        provider: String?,
        accountId: String?,
        issue: SessionIssueLink?,
        workKey: String?
    ) async throws -> ProjectSessionSummary {
        try await workspace.createGeneralSession(
            projectId: projectId,
            prompt: prompt,
            attachments: attachments,
            requestId: requestId,
            quoteRefs: quoteRefs,
            excludeMemoryIds: excludeMemoryIds,
            provider: provider,
            accountId: accountId,
            issue: issue,
            workKey: workKey
        )
    }
}

public enum HomeRecentSessionResolver {
    public static func latestNonArchived(
        in projects: [ProjectSummary],
        selectedProjectId: String?
    ) -> (project: ProjectSummary, session: ProjectSessionSummary)? {
        var best: (project: ProjectSummary, session: ProjectSessionSummary)?
        for project in projects where selectedProjectId == nil || project.id == selectedProjectId {
            for session in project.sessions where !session.isArchived && session.projectId == project.id {
                if let current = best {
                    let currentDate = current.session.updatedAt ?? .distantPast
                    let nextDate = session.updatedAt ?? .distantPast
                    if nextDate > currentDate {
                        best = (project, session)
                    }
                } else {
                    best = (project, session)
                }
            }
        }
        return best
    }
}

struct HomeRecentConversationCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let project: ProjectSummary
    let session: ProjectSessionSummary
    let onOpen: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let failed = session.statusTone == .failed
        let heading = failed ? "이어서 확인할 일" : "최근 대화"

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(heading)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .accessibilityAddTraits(.isHeader)
            NaraRow(
                title: session.title,
                subtitle: "\(project.name) · \(session.statusLabelKo) · 이전 대화 열기",
                state: failed ? .failed : .normal,
                action: onOpen
            ) {
                Image(systemName: failed ? "exclamationmark.triangle" : "clock")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(failed ? palette.failed : palette.fg3)
                    .accessibilityHidden(true)
            }
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)
                    .fill(palette.hov)
            )
            .accessibilityIdentifier("home-recent-session-card")
            .accessibilityHint("기존 대화를 엽니다. 새 대화를 만들지 않습니다.")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

public enum NewProjectSessionCopy {
    public static let title = "무엇을 도와드릴까요?"
    public static let subtitle = "카드를 고르면 초안이 채워져요. 내용을 바꾸고 직접 보내세요."
    public static let usageHeading = "사용법 예시"
    public static let issuesHeading = "이어서 확인할 이슈"
    public static let draftProtectedNotice = "이미 작성 중인 초안이 있어 덮어쓰지 않았습니다."
    public static let defaultUsagePresets: [StarterUsagePreset] = [
        StarterUsagePreset(
            id: "structure",
            title: "코드 구조와 시작 파일 파악",
            draftText: "이 프로젝트의 주요 폴더 구조와 먼저 읽어야 할 핵심 파일을 정리해 주세요."
        ),
        StarterUsagePreset(
            id: "recent-changes",
            title: "최근 변경과 주의점 점검",
            draftText: "최근 변경 사항에서 주의할 부분과 확인이 필요한 테스트를 알려 주세요."
        ),
        StarterUsagePreset(
            id: "next-plan",
            title: "다음 작업 계획 초안 세우기",
            draftText: "현재 상태에서 다음 작업을 진행하기 위한 단계별 계획을 제안해 주세요."
        )
    ]

    public static func issueFillAccessibilityLabel(_ item: StarterIssueItem) -> String {
        "#\(item.number) 질문 초안 채우기"
    }

    public static func issueDetailAccessibilityLabel(_ item: StarterIssueItem) -> String {
        "#\(item.number) 상세 보기"
    }
}

@MainActor
@Observable
public final class NewProjectSessionViewModel {
    private struct ComposerDraftScopeKey: Hashable {
        let hostBoundaryKey: String
        let projectId: String
    }

    public private(set) var cardState = StarterIssuesCardState()
    public var draftText: String = "" {
        didSet {
            if !isRestoringScope, let scope = activeScopeKey {
                draftsByScope[scope] = draftText
            }
            if draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                cardState.selectedIssueRef = nil
            }
        }
    }
    public var attachments: [ChatAttachmentDraft] = [] {
        didSet {
            if !isRestoringScope, let scope = activeScopeKey {
                attachmentsByScope[scope] = attachments
            }
        }
    }
    public var isComposingIME: Bool = false
    public private(set) var isSending: Bool = false
    public var sendError: String?
    public var draftNotice: String?
    public var detailIssue: StarterIssueItem?
    public private(set) var cursorEndToken: Int = 0
    public private(set) var activeProjectId: String?
    public private(set) var activeHostBoundaryKey: String?

    private var activeScopeKey: ComposerDraftScopeKey?
    private var draftsByScope: [ComposerDraftScopeKey: String] = [:]
    private var attachmentsByScope: [ComposerDraftScopeKey: [ChatAttachmentDraft]] = [:]
    private var isRestoringScope = false
    private var contextGeneration: UInt64 = 0
    private var loadTask: Task<Void, Never>?

    public init() {}

    public var composerContext: StarterComposerContext {
        StarterComposerContext(
            draftText: draftText,
            attachmentCount: attachments.count,
            isComposingIME: isComposingIME,
            hasConflict: false,
            isSending: isSending,
            isRecovering: false
        )
    }

    private func resolvedBoundaryKey(hostId: String?, hostBoundaryKey: String?) -> String {
        if let hostBoundaryKey, !hostBoundaryKey.isEmpty {
            return hostBoundaryKey
        }
        if let hostId, !hostId.isEmpty {
            return hostId
        }
        return "offline"
    }

    public func activateProject(
        projectId: String,
        hostId: String?,
        hostBoundaryKey: String? = nil,
        isLocked: Bool,
        client: (any NewProjectSessionClient)?
    ) {
        loadTask?.cancel()
        let boundary = resolvedBoundaryKey(hostId: hostId, hostBoundaryKey: hostBoundaryKey)
        let nextScope = ComposerDraftScopeKey(hostBoundaryKey: boundary, projectId: projectId)
        let scopeChanged = activeScopeKey != nextScope
        if let previousScope = activeScopeKey, scopeChanged {
            draftsByScope[previousScope] = draftText
            attachmentsByScope[previousScope] = attachments
        }
        if scopeChanged {
            contextGeneration &+= 1
        }
        activeScopeKey = nextScope
        activeProjectId = projectId
        activeHostBoundaryKey = boundary
        isRestoringScope = true
        draftText = draftsByScope[nextScope] ?? ""
        attachments = attachmentsByScope[nextScope] ?? []
        isRestoringScope = false
        if scopeChanged {
            cardState.selectedIssueRef = nil
        }
        sendError = nil
        draftNotice = nil
        detailIssue = nil

        guard let client, let hostId, !hostId.isEmpty, !isLocked else {
            _ = StarterIssuesStateReducer.switchContext(
                state: &cardState,
                hostId: hostId,
                projectId: projectId,
                capabilitiesSupported: false,
                isLocked: isLocked || hostId == nil
            )
            return
        }

        let generation = StarterIssuesStateReducer.switchContext(
            state: &cardState,
            hostId: hostId,
            projectId: projectId,
            capabilitiesSupported: true,
            isLocked: false
        )
        guard let generation else { return }

        loadTask = Task { [weak self] in
            guard let self else { return }
            do {
                let supported = try await client.starterIssuesSupported()
                guard !Task.isCancelled else { return }
                if !supported {
                    _ = StarterIssuesStateReducer.applyListFailure(
                        state: &self.cardState,
                        generation: generation,
                        hostId: hostId,
                        projectId: projectId,
                        reason: .unsupported
                    )
                    return
                }
                let list = try await client.fetchStarterIssues(
                    projectId: projectId,
                    limit: StarterIssuesContract.defaultLimit
                )
                guard !Task.isCancelled else { return }
                _ = StarterIssuesStateReducer.applyListSuccess(
                    state: &self.cardState,
                    generation: generation,
                    hostId: hostId,
                    projectId: projectId,
                    result: list
                )
            } catch let domainError as DomainError {
                guard !Task.isCancelled else { return }
                let reason = StarterIssuesDraftPolicy.classifyError(domainError, forSend: false)
                _ = StarterIssuesStateReducer.applyListFailure(
                    state: &self.cardState,
                    generation: generation,
                    hostId: hostId,
                    projectId: projectId,
                    reason: reason
                )
            } catch {
                guard !Task.isCancelled else { return }
                _ = StarterIssuesStateReducer.applyListFailure(
                    state: &self.cardState,
                    generation: generation,
                    hostId: hostId,
                    projectId: projectId,
                    reason: .transportOrDecodeFailure(UserFacingCopy.errorMessageKo(error))
                )
            }
        }
    }

    @discardableResult
    public func selectUsagePreset(_ preset: StarterUsagePreset) -> Bool {
        guard !isSending else { return false }
        sendError = nil
        let fill = StarterIssuesDraftPolicy.applyUsageStarter(
            preset,
            to: composerContext,
            instantSendEnabled: false
        )
        guard fill.didFill else {
            draftNotice = NewProjectSessionCopy.draftProtectedNotice
            return false
        }
        draftNotice = nil
        draftText = fill.draftText
        cardState.selectedIssueRef = nil
        cursorEndToken &+= 1
        return true
    }

    @discardableResult
    public func selectIssueForDraft(
        _ item: StarterIssueItem,
        projectId: String,
        hostId: String?
    ) -> Bool {
        guard !isSending else { return false }
        sendError = nil
        guard let hostId, !hostId.isEmpty else {
            sendError = StarterIssueSendBlockReason.hostContextChanged.userFacingMessageKo
            return false
        }
        let fill = StarterIssuesDraftPolicy.applyIssueSelection(
            item,
            projectId: projectId,
            hostId: hostId,
            to: composerContext,
            instantSendEnabled: false
        )
        guard fill.didFill else {
            draftNotice = NewProjectSessionCopy.draftProtectedNotice
            return false
        }
        draftNotice = nil
        draftText = fill.draftText
        cardState.selectedIssueRef = fill.selectedIssueRef
        cursorEndToken &+= 1
        return true
    }

    public func clearSelectedIssue() {
        cardState.selectedIssueRef = nil
    }

    public func submitExplicitSend(
        projectId: String,
        hostId: String?,
        hostBoundaryKey: String? = nil,
        canCompose: Bool,
        client: (any NewProjectSessionClient)?,
        quoteRefs: [QuoteRef] = [],
        excludeMemoryIds: [String] = [],
        provider: String? = nil,
        accountId: String? = nil
    ) async -> ProjectSessionSummary? {
        guard !isSending else { return nil }
        let submittedRawDraft = draftText
        let trimmed = submittedRawDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let submittedAttachments = attachments
        guard !trimmed.isEmpty || !submittedAttachments.isEmpty else { return nil }
        guard canCompose else {
            sendError = StarterIssueSendBlockReason.readonlyScope.userFacingMessageKo
            return nil
        }
        guard let client, let hostId, !hostId.isEmpty else {
            sendError = StarterIssueSendBlockReason.hostContextChanged.userFacingMessageKo
            return nil
        }

        let boundary = resolvedBoundaryKey(hostId: hostId, hostBoundaryKey: hostBoundaryKey)
        let submittedScope = ComposerDraftScopeKey(hostBoundaryKey: boundary, projectId: projectId)
        let submittedAttachmentIds = Set(submittedAttachments.map(\.id))
        let startContextGeneration = contextGeneration

        isSending = true
        sendError = nil
        draftNotice = nil
        defer { isSending = false }

        var verifiedIssueLink: SessionIssueLink?
        var verifiedWorkKey: String?
        if let ref = cardState.selectedIssueRef {
            if ref.hostId != hostId || ref.projectId != projectId {
                cardState.selectedIssueRef = nil
                sendError = StarterIssueSendBlockReason.hostContextChanged.userFacingMessageKo
                return nil
            }
            let decision = await client.revalidateForSend(
                ref: ref,
                draftText: submittedRawDraft,
                attachmentCount: submittedAttachments.count
            )
            guard contextGeneration == startContextGeneration else { return nil }
            switch decision {
            case .allowed(let verifiedIssue, let verifiedRef):
                let cleanRepo = verifiedIssue.repo.isEmpty ? verifiedRef.repo : verifiedIssue.repo
                if !cleanRepo.isEmpty, verifiedRef.number > 0 {
                    verifiedIssueLink = SessionIssueLink(
                        number: verifiedRef.number,
                        repo: cleanRepo,
                        title: verifiedIssue.title
                    )
                    verifiedWorkKey = "issue:\(cleanRepo)#\(verifiedRef.number)"
                }
            case .blocked(let reason, let preservedDraft, _, let clearedIssueRef):
                if draftText == submittedRawDraft {
                    draftText = preservedDraft
                }
                if clearedIssueRef {
                    cardState.selectedIssueRef = nil
                }
                cardState.lastBlockReason = reason
                sendError = reason.userFacingMessageKo
                return nil
            }
        }

        do {
            let created = try await client.createGeneralSession(
                projectId: projectId,
                prompt: trimmed,
                attachments: submittedAttachments,
                requestId: UUID().uuidString,
                quoteRefs: quoteRefs,
                excludeMemoryIds: excludeMemoryIds,
                provider: provider,
                accountId: accountId,
                issue: verifiedIssueLink,
                workKey: verifiedWorkKey
            )
            if contextGeneration != startContextGeneration {
                if draftsByScope[submittedScope] == submittedRawDraft {
                    draftsByScope[submittedScope] = ""
                }
                if var scopedAttachments = attachmentsByScope[submittedScope] {
                    scopedAttachments.removeAll { submittedAttachmentIds.contains($0.id) }
                    attachmentsByScope[submittedScope] = scopedAttachments
                }
                return nil
            }
            if draftText == submittedRawDraft {
                draftText = ""
            } else if !submittedRawDraft.isEmpty, draftText.hasPrefix(submittedRawDraft) {
                let remainder = String(draftText.dropFirst(submittedRawDraft.count))
                draftText = remainder.trimmingCharacters(in: .whitespacesAndNewlines)
            }
            attachments.removeAll { submittedAttachmentIds.contains($0.id) }
            draftsByScope[submittedScope] = draftText
            attachmentsByScope[submittedScope] = attachments
            cardState.selectedIssueRef = nil
            return created
        } catch let recallError as ConversationRecallApiError {
            guard contextGeneration == startContextGeneration else { return nil }
            let reason = ConversationRecallPolicy.classifyError(recallError)
            sendError = reason.userFacingMessageKo
            return nil
        } catch let domainError as DomainError {
            guard contextGeneration == startContextGeneration else { return nil }
            if ConversationRecallPolicy.isRecallSendError(
                domainError,
                sentQuotes: !quoteRefs.isEmpty,
                sentExcludes: !excludeMemoryIds.isEmpty
            ) {
                sendError = ConversationRecallPolicy.classifyError(domainError).userFacingMessageKo
                return nil
            }
            let reason = StarterIssuesDraftPolicy.classifyError(domainError, forSend: true)
            cardState.lastBlockReason = reason
            sendError = reason.userFacingMessageKo
            return nil
        } catch {
            guard contextGeneration == startContextGeneration else { return nil }
            sendError = UserFacingCopy.errorMessageKo(error)
            return nil
        }
    }
}

public struct NewProjectSessionView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.providerDirectory) private var providers
    private let projectId: String
    private let projectName: String
    private let connection: ConnectionStore
    private let projectsStore: ProjectsStore?
    private let estopActive: Bool
    private let hostMode: HostMode?
    private let customClient: (any NewProjectSessionClient)?
    private let customRecallClient: (any ConversationRecallClientProtocol)?
    private let selectedNewChatAccounts: [ProviderId: String]
    private let onManageMemories: (() -> Void)?
    private let onCreatedSession: (ProjectSessionSummary) -> Void
    private let onOpenExistingSession: (String, String, String, String?) -> Void

    @State private var viewModel = NewProjectSessionViewModel()
    @State private var recallController = NewSessionRecallController()
    @State private var showRecallSearch = false
    @State private var browsingMaterials = false
    @State private var materialBoundary: String?
    @FocusState private var composerFocused: Bool
    @AppStorage("newSession.showStarters") private var showStarters = true

    public init(
        projectId: String,
        projectName: String,
        connection: ConnectionStore,
        projectsStore: ProjectsStore? = nil,
        estopActive: Bool = false,
        hostMode: HostMode? = nil,
        client: (any NewProjectSessionClient)? = nil,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        selectedNewChatAccounts: [ProviderId: String] = [:],
        onManageMemories: (() -> Void)? = nil,
        onCreatedSession: @escaping (ProjectSessionSummary) -> Void,
        onOpenExistingSession: @escaping (String, String, String, String?) -> Void
    ) {
        self.projectId = projectId
        self.projectName = projectName
        self.connection = connection
        self.projectsStore = projectsStore
        self.estopActive = estopActive
        self.hostMode = hostMode
        self.customClient = client
        self.customRecallClient = recallClient
        self.selectedNewChatAccounts = selectedNewChatAccounts
        self.onManageMemories = onManageMemories
        self.onCreatedSession = onCreatedSession
        self.onOpenExistingSession = onOpenExistingSession
    }

    private var activeClient: (any NewProjectSessionClient)? {
        if let customClient { return customClient }
        return connection.state.workspace.map(LiveNewProjectSessionClient.init)
    }

    private var activeRecallClient: (any ConversationRecallClientProtocol)? {
        if let customRecallClient { return customRecallClient }
        return connection.state.workspace?.conversationRecallClient()
    }

    private var isConnected: Bool {
        connection.state.activeProfile != nil && !connection.state.requiresRepair
    }

    private var connectionBoundaryKey: String {
        let profile = connection.state.activeProfile
        let host = profile?.id ?? "offline"
        let env = profile?.environmentId ?? "none"
        return "\(host):\(env):\(connection.state.pairedGeneration)"
    }

    private var canCompose: Bool {
        isConnected
            && connection.state.activeProfile?.scope == .standard
            && !estopActive
            && hostMode != .quarantine
            && hostMode != .adopting
    }

    private var composerFooterLabel: String {
        if !isConnected {
            return "오프라인 상태입니다. 연결 후 직접 전송할 수 있습니다."
        }
        if estopActive {
            return "전체 정지 중에는 새 대화를 시작할 수 없습니다."
        }
        if hostMode == .quarantine || hostMode == .adopting {
            return "호스트 점검 중에는 새 대화를 시작할 수 없습니다."
        }
        if connection.state.activeProfile?.scope != .standard {
            return "읽기 전용 연결에서는 새 대화를 시작하거나 전송할 수 없습니다."
        }
        return "\(projectName) · 일반 새 대화 · 직접 보내야 시작됩니다."
    }

    private var newChatProvider: String? {
        let defaultProvider = projectsStore?.state.projects.first { $0.id == projectId }?.defaultProvider
        let override = NewChatAccountOverride.resolve(
            defaultProvider: defaultProvider, selected: selectedNewChatAccounts, providers: providers
        )
        return override?.provider ?? defaultProvider
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    if projectsStore == nil || !isConnected {
                        Text(NewProjectSessionCopy.title)
                            .font(AgentFlowFont.h2)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityAddTraits(.isHeader)
                            .accessibilityIdentifier("new-session-title")
                        Text(NewProjectSessionCopy.subtitle)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("new-session-subtitle")
                    }
                    HStack {
                        StatusPill(text: projectName, tone: .idle)
                        Spacer(minLength: AgentFlowSpace.u2)
                        Button {
                            showStarters.toggle()
                        } label: {
                            Text(showStarters ? "시작 카드 숨기기" : "시작 카드 보기")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                                .frame(minHeight: AgentFlowComponentSize.controlMd)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("new-session-toggle-starters")
                    }
                }

                if estopActive {
                    NaraNote(
                        message: "\(UserFacingCopy.globalHaltLabel) 적용 중",
                        reason: "전체 정지 중에는 새 대화를 시작할 수 없어요.",
                        tone: .failed
                    )
                    .accessibilityIdentifier("new-session-estop-note")
                }

                if let sendError = viewModel.sendError {
                    NaraNote(
                        message: "전송하지 못했어요",
                        reason: sendError,
                        tone: .failed,
                        actionTitle: NaraCopy.closeAction,
                        onAction: { viewModel.sendError = nil }
                    )
                    .accessibilityIdentifier("new-session-send-error")
                }

                if let draftNotice = viewModel.draftNotice {
                    NaraNote(message: "초안 보호", reason: draftNotice, tone: .neutral)
                        .accessibilityIdentifier("new-session-draft-notice")
                }

                if let projectsStore, isConnected {
                    ProjectStartPanel(
                        projectId: projectId,
                        projectName: projectName,
                        projects: projectsStore,
                        showSuggestions: showStarters && !viewModel.isSending,
                        onBrowseMaterials: {
                            composerFocused = false
                            materialBoundary = connectionBoundaryKey
                            browsingMaterials = true
                        },
                        onSuggest: { prompt in
                            let preset = StarterUsagePreset(id: "project-start", title: projectName, draftText: prompt)
                            if viewModel.selectUsagePreset(preset) {
                                composerFocused = true
                            }
                        },
                        isProjectPM: false
                    )
                }

                if activeRecallClient != nil {
                    NewSessionApprovedMemoriesCard(
                        controller: recallController,
                        client: activeRecallClient,
                        onManageMemories: onManageMemories
                    )
                }

                if showStarters {
                    issuesSection(palette: palette)
                    if projectsStore == nil || !isConnected {
                        usageSection(palette: palette)
                    }
                }
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u3)
            .padding(.bottom, AgentFlowSpace.u5)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .scrollDismissesKeyboard(.interactively)
        .screenBackground(palette)
        .navigationTitle("새 대화")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .safeAreaInset(edge: .bottom, spacing: 0) {
            VStack(spacing: AgentFlowSpace.u1) {
                if let ref = viewModel.cardState.selectedIssueRef {
                    HStack(spacing: AgentFlowSpace.u2) {
                        StatusPill(text: "#\(ref.number) 이슈 연결됨", tone: .running)
                        Spacer(minLength: 0)
                        Button("선택 해제") {
                            viewModel.clearSelectedIssue()
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("new-session-clear-issue")
                    }
                    .padding(.horizontal, AgentFlowSpace.u4)
                }

                if !recallController.attachedQuotes.isEmpty || recallController.quoteVerificationError != nil {
                    AttachedQuotesBannerView(
                        quotes: recallController.attachedQuotes,
                        refusal: recallController.quoteVerificationError,
                        isVerifying: recallController.isVerifyingQuotes,
                        onRemoveQuote: { sid, iid in
                            recallController.removeQuote(sessionId: sid, itemId: iid)
                        },
                        onDismissRefusal: {
                            recallController.clearError()
                        }
                    )
                    .padding(.horizontal, AgentFlowSpace.u4)
                }

                let trimmed = viewModel.draftText.trimmingCharacters(in: .whitespacesAndNewlines)
                let canOpenRecallSearch = projectsStore != nil && activeRecallClient != nil
                UnifiedChatComposer(
                    text: Binding(
                        get: { viewModel.draftText },
                        set: { viewModel.draftText = $0 }
                    ),
                    voiceContext: [projectId, connection.state.activeProfile?.id],
                    placeholder: "프로젝트에서 진행할 일을 입력하세요",
                    compactPlaceholder: "작업 입력",
                    isSending: viewModel.isSending || recallController.isVerifyingQuotes,
                    canSend: canCompose
                        && !viewModel.isSending
                        && !recallController.isVerifyingQuotes
                        && (!trimmed.isEmpty || !viewModel.attachments.isEmpty),
                    isInputDisabled: viewModel.isSending || recallController.isVerifyingQuotes,
                    isFocused: $composerFocused,
                    directoryTarget: .project(projectId),
                    directoryProvider: newChatProvider,
                    onRecallQuote: canOpenRecallSearch ? { showRecallSearch = true } : nil,
                    attachments: Binding(
                        get: { viewModel.attachments },
                        set: { viewModel.attachments = $0 }
                    ),
                    onAttachmentError: { viewModel.sendError = $0 },
                    footerLabel: composerFooterLabel,
                    footerStyle: canCompose ? .workspace : .status,
                    cursorEndRequestToken: viewModel.cursorEndToken,
                    textFieldIdentifier: "new-session-composer-field",
                    sendButtonIdentifier: "new-session-composer-send",
                    onSubmit: triggerExplicitSend
                )
            }
            .background(palette.bg)
        }
        .sheet(item: $viewModel.detailIssue) { item in
            StarterIssueDetailSheet(
                item: item,
                projectName: projectName,
                onFillDraft: {
                    viewModel.detailIssue = nil
                    if viewModel.selectIssueForDraft(
                        item,
                        projectId: projectId,
                        hostId: connection.state.activeProfile?.id
                    ) {
                        composerFocused = true
                    }
                },
                onOpenLatestSession: item.latestSessionId.map { sid in
                    {
                        viewModel.detailIssue = nil
                        onOpenExistingSession(projectId, projectName, sid, item.latestSessionTitle)
                    }
                }
            )
        }
        #if os(iOS)
        .fullScreenCover(isPresented: $browsingMaterials, onDismiss: {
            defer { materialBoundary = nil }
            guard isConnected, materialBoundary == connectionBoundaryKey,
                  let projectsStore, projectsStore.state.serverCapabilities.supportsProjectsMaterials,
                  projectsStore.state.projects.contains(where: { $0.id == projectId }) else { return }
            projectsStore.send(.loadMaterials(projectId: projectId, query: nil))
        }) {
            if let projectsStore, isConnected, materialBoundary == connectionBoundaryKey,
               projectsStore.state.serverCapabilities.supportsProjectsMaterials,
               projectsStore.state.projects.contains(where: { $0.id == projectId }) {
                ProjectMaterialsBrowserSheet(
                    projectId: projectId,
                    projectName: projectName,
                    projects: projectsStore,
                    canAttachForSend: false,
                    onAttachMaterial: nil
                )
            }
        }
        #else
        .sheet(isPresented: $browsingMaterials, onDismiss: {
            defer { materialBoundary = nil }
            guard isConnected, materialBoundary == connectionBoundaryKey,
                  let projectsStore, projectsStore.state.serverCapabilities.supportsProjectsMaterials,
                  projectsStore.state.projects.contains(where: { $0.id == projectId }) else { return }
            projectsStore.send(.loadMaterials(projectId: projectId, query: nil))
        }) {
            if let projectsStore, isConnected, materialBoundary == connectionBoundaryKey,
               projectsStore.state.serverCapabilities.supportsProjectsMaterials,
               projectsStore.state.projects.contains(where: { $0.id == projectId }) {
                ProjectMaterialsBrowserSheet(
                    projectId: projectId,
                    projectName: projectName,
                    projects: projectsStore,
                    canAttachForSend: false,
                    onAttachMaterial: nil
                )
            }
        }
        #endif
        .onChange(of: connectionBoundaryKey) { _, _ in
            browsingMaterials = false
        }
        #if os(iOS)
        .fullScreenCover(isPresented: $showRecallSearch) {
            if let projectsStore {
                TranscriptSearch(
                    store: projectsStore,
                    connection: connection,
                    initialProjectId: projectId,
                    initialOwnerOnly: true,
                    recallClientOverride: activeRecallClient,
                    onQuoteOnce: { source in
                        guard let hostId = connection.state.activeProfile?.id else { return }
                        _ = recallController.attachQuote(AttachedQuoteDraft(source: source, hostId: hostId))
                    },
                    onApprovedMemory: { _ in
                        Task {
                            await recallController.loadForNewSession(
                                projectId: projectId,
                                hostId: connection.state.activeProfile?.id,
                                isConnected: isConnected,
                                requiresRepair: connection.state.requiresRepair,
                                scope: connection.state.activeProfile?.scope,
                                client: activeRecallClient,
                                onUnauthorized: { connection.send(.sessionUnauthorized) }
                            )
                        }
                    },
                    open: { session, project in
                        showRecallSearch = false
                        onOpenExistingSession(project.id, project.name, session.id, session.title)
                    }
                )
            }
        }
        #else
        .sheet(isPresented: $showRecallSearch) {
            if let projectsStore {
                TranscriptSearch(
                    store: projectsStore,
                    connection: connection,
                    initialProjectId: projectId,
                    initialOwnerOnly: true,
                    recallClientOverride: activeRecallClient,
                    onQuoteOnce: { source in
                        guard let hostId = connection.state.activeProfile?.id else { return }
                        _ = recallController.attachQuote(AttachedQuoteDraft(source: source, hostId: hostId))
                    },
                    onApprovedMemory: { _ in
                        Task {
                            await recallController.loadForNewSession(
                                projectId: projectId,
                                hostId: connection.state.activeProfile?.id,
                                isConnected: isConnected,
                                requiresRepair: connection.state.requiresRepair,
                                scope: connection.state.activeProfile?.scope,
                                client: activeRecallClient,
                                onUnauthorized: { connection.send(.sessionUnauthorized) }
                            )
                        }
                    },
                    open: { session, project in
                        showRecallSearch = false
                        onOpenExistingSession(project.id, project.name, session.id, session.title)
                    }
                )
            }
        }
        #endif
        .onChange(of: "\(projectId)-\(connectionBoundaryKey)") { _, _ in
            showRecallSearch = false
        }
        .task(id: "\(projectId)-\(connectionBoundaryKey)-\(connection.state.requiresRepair)") {
            viewModel.activateProject(
                projectId: projectId,
                hostId: connection.state.activeProfile?.id,
                hostBoundaryKey: connectionBoundaryKey,
                isLocked: !isConnected,
                client: activeClient
            )
            recallController.resetForConnectionChange(
                hostId: connection.state.activeProfile?.id,
                projectId: projectId
            )
            await recallController.loadForNewSession(
                projectId: projectId,
                hostId: connection.state.activeProfile?.id,
                isConnected: isConnected,
                requiresRepair: connection.state.requiresRepair,
                scope: connection.state.activeProfile?.scope,
                client: activeRecallClient,
                onUnauthorized: { connection.send(.sessionUnauthorized) }
            )
        }
        .onChange(of: scenePhase) { oldPhase, newPhase in
            guard newPhase == .active, oldPhase != .active else { return }
            Task {
                await recallController.loadForNewSession(
                    projectId: projectId,
                    hostId: connection.state.activeProfile?.id,
                    isConnected: isConnected,
                    requiresRepair: connection.state.requiresRepair,
                    scope: connection.state.activeProfile?.scope,
                    client: activeRecallClient,
                    onUnauthorized: { connection.send(.sessionUnauthorized) }
                )
            }
        }
    }

    @ViewBuilder
    private func issuesSection(palette: AgentFlowPalette) -> some View {
        switch viewModel.cardState.loadState {
        case .idle:
            EmptyView()
        case .loading:
            HStack(spacing: AgentFlowSpace.u2) {
                ProgressView()
                Text("이어서 확인할 이슈를 확인하는 중…")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
            .accessibilityIdentifier("new-session-issues-loading")
        case .unsupported:
            InlineNotice(
                tone: .idle,
                icon: "info.circle",
                title: "이슈 추천 미지원",
                detail: "현재 서버에서는 이슈 추천을 지원하지 않습니다. 아래 사용법 예시나 직접 입력으로 새 대화를 시작할 수 있습니다."
            )
            .accessibilityIdentifier("new-session-issues-unsupported")
        case .failed(let reason):
            InlineNotice(
                tone: .needs,
                icon: "exclamationmark.triangle",
                title: "이슈를 불러오지 못했습니다",
                detail: reason.userFacingMessageKo
            )
            .accessibilityIdentifier("new-session-issues-failed")
        case .loaded(let result):
            if result.status == .ok && !result.items.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text(NewProjectSessionCopy.issuesHeading)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("new-session-issues-list")
                    ForEach(result.items) { item in
                        issueCard(item, palette: palette)
                    }
                }
            } else if result.status != .ok {
                let detail = StarterIssueSendBlockReason.invalidIssue(
                    StarterIssueRevalidationStatus(rawValue: result.status.rawValue) ?? .stale
                ).userFacingMessageKo
                InlineNotice(tone: .idle, icon: "info.circle", title: "이어서 확인할 이슈 없음", detail: detail)
                    .accessibilityIdentifier("new-session-issues-status")
            }
        }
    }

    private func issueCard(_ item: StarterIssueItem, palette: AgentFlowPalette) -> some View {
        let isSelected = viewModel.cardState.selectedIssueRef?.number == item.number
            && viewModel.cardState.selectedIssueRef?.repo.caseInsensitiveCompare(item.repo) == .orderedSame
        let tone: StatusTone = item.reasonKind == .needsConfirmation
            ? .needs
            : (item.reasonKind == .failedWork ? .failed : .running)

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                StatusPill(text: item.reasonKind.labelKo, tone: tone)
                Text("#\(item.number)")
                    .font(AgentFlowFont.monoSmall.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                if isSelected {
                    StatusPill(text: "초안 선택됨", tone: .done)
                }
            }
            Text(item.title)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
            if let latestTitle = item.latestSessionTitle {
                Text("최근 연결 대화: \(latestTitle)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: AgentFlowSpace.u2) {
                Button {
                    if viewModel.selectIssueForDraft(
                        item,
                        projectId: projectId,
                        hostId: connection.state.activeProfile?.id
                    ) {
                        composerFocused = true
                    }
                } label: {
                    Text("질문 초안 채우기")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.controlMd)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(palette.sel)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityLabel(NewProjectSessionCopy.issueFillAccessibilityLabel(item))
                .accessibilityHint("입력창에 질문 초안만 채웁니다. 전송하지 않습니다.")
                .accessibilityIdentifier("starter-issue-fill-\(item.number)")

                Button {
                    composerFocused = false
                    viewModel.detailIssue = item
                } label: {
                    Text("상세 보기")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .frame(minWidth: AgentFlowComponentSize.controlLg + AgentFlowSpace.u9, minHeight: AgentFlowComponentSize.controlMd)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(palette.s2)
                        )
                        .contentShape(Rectangle())
                }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityLabel(NewProjectSessionCopy.issueDetailAccessibilityLabel(item))
                .accessibilityHint("이슈 상세와 이전 대화 열기를 읽기 전용으로 봅니다.")
                .accessibilityIdentifier("starter-issue-detail-\(item.number)")
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(borderColor: isSelected ? palette.fg3 : nil)
    }

    private func usageSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text(NewProjectSessionCopy.usageHeading)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("new-session-usage-list")
            ForEach(NewProjectSessionCopy.defaultUsagePresets) { preset in
                Button {
                    if viewModel.selectUsagePreset(preset) {
                        composerFocused = true
                    }
                } label: {
                    HStack(spacing: AgentFlowSpace.u3) {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text(preset.title)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                            Text(preset.draftText)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                        Image(systemName: "arrow.up.right")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                            .accessibilityHidden(true)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, minHeight: 52, alignment: .leading)
                    .agentFlowCard()
                    .contentShape(Rectangle())
                }
                .buttonStyle(TactileCardButtonStyle())
                .accessibilityHint("입력창에 초안만 채웁니다. 전송하지 않습니다.")
                .accessibilityIdentifier("starter-usage-\(preset.id)")
            }
        }
    }

    private func triggerExplicitSend() {
        composerFocused = false
        let startBoundaryKey = connectionBoundaryKey
        let startHostId = connection.state.activeProfile?.id
        let startProjectId = projectId
        Task {
            var verifiedQuoteRefs: [QuoteRef] = []
            var verifiedExcludes: [String] = []
            if !recallController.attachedQuotes.isEmpty || !recallController.excludedMemoryIds.isEmpty {
                let verification = await recallController.verifyBeforeSend(
                    projectId: startProjectId,
                    hostId: startHostId,
                    isConnected: isConnected,
                    requiresRepair: connection.state.requiresRepair,
                    scope: connection.state.activeProfile?.scope,
                    client: activeRecallClient,
                    onUnauthorized: { connection.send(.sessionUnauthorized) }
                )
                guard connectionBoundaryKey == startBoundaryKey,
                      connection.state.activeProfile?.id == startHostId,
                      projectId == startProjectId else {
                    return
                }
                switch verification {
                case .success(let verified):
                    let currentlyAttached = Set(recallController.attachedQuotes.map(\.ref))
                    verifiedQuoteRefs = verified.quoteRefs.filter { currentlyAttached.contains($0) }
                    verifiedExcludes = verified.excludeMemoryIds
                case .failure(let reason):
                    viewModel.sendError = reason.userFacingMessageKo
                    return
                }
            }
            guard connectionBoundaryKey == startBoundaryKey,
                  connection.state.activeProfile?.id == startHostId,
                  projectId == startProjectId else {
                return
            }
            var resolvedAccountOverride = NewChatAccountOverride()
            if connection.state.canEditWorkspace {
                guard let resolved = viewModel.accountOverride(
                    defaultProvider: projectsStore?.state.projects.first { $0.id == startProjectId }?.defaultProvider,
                    selected: selectedNewChatAccounts,
                    providers: providers
                ) else { return }
                resolvedAccountOverride = resolved
            }
            if let created = await viewModel.submitExplicitSend(
                projectId: startProjectId,
                hostId: startHostId,
                hostBoundaryKey: startBoundaryKey,
                canCompose: canCompose,
                client: activeClient,
                quoteRefs: verifiedQuoteRefs,
                excludeMemoryIds: verifiedExcludes,
                provider: resolvedAccountOverride.provider,
                accountId: resolvedAccountOverride.accountId
            ) {
                recallController.clearQuotesAfterSend()
                onCreatedSession(created)
            }
        }
    }
}

private struct StarterIssueDetailSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    let item: StarterIssueItem
    let projectName: String
    let onFillDraft: () -> Void
    let onOpenLatestSession: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NaraSheet(
            title: "이슈 #\(item.number)",
            onClose: { dismiss() },
            footerTitle: "질문 초안 채우기",
            onFooterAction: onFillDraft
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                KeyValueCard(rows: [
                    ("프로젝트", projectName),
                    ("저장소", item.repo),
                    ("이슈 번호", "#\(item.number)"),
                    ("추천 이유", item.reasonKind.labelKo),
                    ("연결된 대화", "\(item.linkedSessionCount)개"),
                    ("최근 활동", item.lastActivityAt)
                ])
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("이슈 제목 (읽기 전용)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    Text(item.title)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()

                if let onOpenLatestSession {
                    Button("이전 대화 열기", action: onOpenLatestSession)
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("starter-issue-detail-open-session")
                }
            }
            .padding(.bottom, AgentFlowSpace.u2)
        }
        .presentationDetents([.medium, .large])
    }
}
