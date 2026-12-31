import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Observation
import SwiftUI

public enum BotDetailWorkspaceTab: String, CaseIterable, Identifiable, Sendable {
    case memory = "기억 · 그래프"
    case tone = "말투"
    case pages = "생성 문서"

    public var id: String { rawValue }
}

public enum BotMemorySectionFilter: String, CaseIterable, Identifiable, Sendable {
    case all = "전체"
    case botNotes = "봇 기억"
    case globalApproved = "전역 승인"
    case graph = "출처 · 그래프"
    case audit = "감사 · 복구"

    public var id: String { rawValue }
}

public enum BotDashboardLifecycleConfirmation: Identifiable, Sendable, Equatable {
    case confirmPreview(BotDashboardPreview)
    case deleteDashboard(botId: String)
    case revokeDashboard(botId: String)
    case updateDecision(item: BotDashboardDecisionItem, targetStatus: BotDashboardDecisionStatus)
    case replaceDraft(question: BotDashboardStarterQuestion)

    public var id: String {
        switch self {
        case .confirmPreview(let preview):
            return "confirm:\(preview.previewSha256)"
        case .deleteDashboard(let botId):
            return "delete:\(botId)"
        case .revokeDashboard(let botId):
            return "revoke:\(botId)"
        case .updateDecision(let item, let status):
            return "decision:\(item.itemId):\(status.rawValue)"
        case .replaceDraft(let question):
            return "replace:\(question.questionId)"
        }
    }
}

public enum BotWorkspaceConfirmation: Identifiable, Sendable, Equatable {
    case revokePage(BotPageSummary)
    case forgetMemory(BotMemoryNote)
    case approveMemory(BotMemoryNote)

    public var id: String {
        switch self {
        case .revokePage(let page):
            return "page:\(page.pageId)"
        case .forgetMemory(let note):
            return "forget:\(note.noteId):\(note.rev)"
        case .approveMemory(let note):
            return "approve:\(note.noteId):\(note.rev)"
        }
    }
}

@MainActor
@Observable
public final class BotDashboardMemoryViewModel {
    public private(set) var dashboard: BotDashboardSnapshot?
    public private(set) var dashboardRevoked = false
    public var dashboardError: String?
    public private(set) var tone: BotToneFile?
    public var toneError: String?
    public private(set) var pages: [BotPageSummary] = []
    public var pagesError: String?
    public private(set) var selectedPageBundle: BotPageBundleResponse?
    public var pageBundleError: String?
    public private(set) var isLoadingPageBundle = false
    public private(set) var memoryNotes: [BotMemoryNote] = []
    public private(set) var memoryPack: BotMemoryPackSnapshot?
    public var memoryError: String?
    public var includeInactiveMemory = true
    public var memoryScopeFilter = ""
    public var memorySearchQuery = ""
    public private(set) var globalApprovedMemories: [RecallMemory] = []
    public private(set) var recallAuditEntries: [RecallAuditEntry] = []
    public private(set) var globalRecallNotice: String?
    public private(set) var isLoading = false
    public private(set) var isMutating = false
    public var actionNotice: String?
    public var mutationError: String?
    public private(set) var canMutate = false
    public private(set) var mutationDisabledReason: String?

    private var activeBotId: String?
    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var activeAllowedProjectIds: [String] = []
    private var loadGeneration: UInt64 = 0
    private var dashboardReloadGeneration: UInt64 = 0
    private var memoryLoadGeneration: UInt64 = 0
    private var mutationGeneration: UInt64 = 0
    private var pageBundleGeneration: UInt64 = 0
    private var pageCheckSequence: UInt64 = 0
    private var confirmRequestIdByPreviewSha: [String: String] = [:]

    public init() {}

    public var filteredMemoryNotes: [BotMemoryNote] {
        let query = memorySearchQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        let scope = memoryScopeFilter.trimmingCharacters(in: .whitespacesAndNewlines)
        let nowMillis = Int64(Date().timeIntervalSince1970 * 1000)
        return memoryNotes.filter { note in
            if !includeInactiveMemory && note.effectiveStatus(at: nowMillis).isInactive {
                return false
            }
            if !scope.isEmpty {
                let noteScope = note.scopeRef?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                if !noteScope.localizedCaseInsensitiveContains(scope) {
                    return false
                }
            }
            if !query.isEmpty {
                let matchesTitle = note.title.localizedCaseInsensitiveContains(query)
                let matchesBody = note.body.localizedCaseInsensitiveContains(query)
                let matchesSource = (note.sourceRef ?? "").localizedCaseInsensitiveContains(query)
                let matchesScope = (note.scopeRef ?? "").localizedCaseInsensitiveContains(query)
                if !matchesTitle && !matchesBody && !matchesSource && !matchesScope {
                    return false
                }
            }
            return true
        }
    }

    public var memoryGraphSummary: BotMemoryGraphSummary {
        BotMemoryGraphSummary.build(
            botId: activeBotId ?? "",
            notes: memoryNotes,
            pack: memoryPack,
            globalMemories: globalApprovedMemories,
            auditEntries: recallAuditEntries
        )
    }

    public func confirmRequestId(for previewSha256: String) -> String {
        if let existing = confirmRequestIdByPreviewSha[previewSha256] {
            return existing
        }
        let fresh = "confirm-\(previewSha256.prefix(12))-\(UUID().uuidString.lowercased())"
        confirmRequestIdByPreviewSha[previewSha256] = fresh
        return fresh
    }

    public func updateMutationEligibility(
        canMutate: Bool,
        mutationDisabledReason: String?
    ) {
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
    }

    public func resetForConnectionChange(
        hostId: String?,
        canMutate: Bool,
        mutationDisabledReason: String? = nil
    ) {
        loadGeneration &+= 1
        dashboardReloadGeneration &+= 1
        memoryLoadGeneration &+= 1
        mutationGeneration &+= 1
        pageBundleGeneration &+= 1
        activeHostId = hostId
        activeAuthContextKey = nil
        activeAllowedProjectIds = []
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        dashboard = nil
        dashboardRevoked = false
        dashboardError = nil
        tone = nil
        toneError = nil
        pages = []
        pagesError = nil
        selectedPageBundle = nil
        pageBundleError = nil
        isLoadingPageBundle = false
        memoryNotes = []
        memoryPack = nil
        memoryError = nil
        globalApprovedMemories = []
        recallAuditEntries = []
        globalRecallNotice = nil
        isLoading = false
        isMutating = false
        actionNotice = nil
        mutationError = nil
        confirmRequestIdByPreviewSha = [:]
    }

    public func loadAll(
        botId: String,
        hostId: String?,
        authContextKey: String? = nil,
        canMutate: Bool,
        mutationDisabledReason: String?,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        allowedProjectIds: [String] = [],
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        let resolvedAuthKey = authContextKey ?? "\(hostId ?? "offline"):\(canMutate ? "rw" : "ro")"
        let switchedContext = activeBotId != botId
            || activeHostId != hostId
            || activeAuthContextKey != resolvedAuthKey
        loadGeneration &+= 1
        dashboardReloadGeneration &+= 1
        let gen = loadGeneration
        activeBotId = botId
        activeHostId = hostId
        activeAuthContextKey = resolvedAuthKey
        activeAllowedProjectIds = allowedProjectIds
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason

        if switchedContext {
            memoryLoadGeneration &+= 1
            mutationGeneration &+= 1
            pageBundleGeneration &+= 1
            dashboard = nil
            dashboardRevoked = false
            dashboardError = nil
            tone = nil
            toneError = nil
            pages = []
            pagesError = nil
            selectedPageBundle = nil
            pageBundleError = nil
            isLoadingPageBundle = false
            memoryNotes = []
            memoryPack = nil
            memoryError = nil
            globalApprovedMemories = []
            recallAuditEntries = []
            globalRecallNotice = nil
            isMutating = false
            actionNotice = nil
            mutationError = nil
            confirmRequestIdByPreviewSha = [:]
        }

        guard let client, let hostId, !hostId.isEmpty else {
            isLoading = false
            return
        }

        isLoading = true
        defer {
            if loadGeneration == gen {
                isLoading = false
            }
        }

        let unauthorizedNotifier = UnauthorizedNotifier(onUnauthorized)
        dashboardReloadGeneration &+= 1
        let dashGen = dashboardReloadGeneration
        memoryLoadGeneration &+= 1
        let memGen = memoryLoadGeneration
        async let dashboardResult = Self.fetchResult { try await client.fetchDashboard(botId: botId) }
        async let toneResult = Self.fetchResult { try await client.fetchTone(botId: botId) }
        async let pagesResult = Self.fetchResult { try await client.listPages(botId: botId) }
        async let memoryBatch: Void = reloadMemoryInternal(
            memoryGen: memGen,
            botId: botId,
            hostId: hostId,
            authKey: resolvedAuthKey,
            client: client,
            recallClient: recallClient,
            unauthorizedNotifier: unauthorizedNotifier
        )
        let loadedDashboardResult = await dashboardResult
        let loadedToneResult = await toneResult
        let loadedPagesResult = await pagesResult

        if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey)
            && dashboardReloadGeneration == dashGen {
            switch loadedDashboardResult {
            case .success(let loadedDashboard):
                dashboard = loadedDashboard
                dashboardRevoked = loadedDashboard.state == .revoked
                dashboardError = nil
            case .failure(let error):
                unauthorizedNotifier.notifyIfNeeded(error)
                if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey)
                    && dashboardReloadGeneration == dashGen {
                    dashboardRevoked = BotDashboardMemoryPolicy.isRevokedError(error)
                    dashboardError = BotDashboardMemoryPolicy.userFacingError(error)
                }
            }
        }

        if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey) {
            switch loadedToneResult {
            case .success(let loadedTone):
                tone = loadedTone
                toneError = nil
            case .failure(let error):
                unauthorizedNotifier.notifyIfNeeded(error)
                if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey) {
                    toneError = BotDashboardMemoryPolicy.userFacingError(error)
                }
            }
        }

        if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey) {
            switch loadedPagesResult {
            case .success(let loadedPages):
                pages = loadedPages
                pagesError = nil
            case .failure(let error):
                unauthorizedNotifier.notifyIfNeeded(error)
                if isCurrentLoad(gen: gen, botId: botId, hostId: hostId, authKey: resolvedAuthKey) {
                    pagesError = BotDashboardMemoryPolicy.userFacingError(error)
                }
            }
        }
        await memoryBatch
    }

    public func reloadDashboard(
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return
        }
        dashboardReloadGeneration &+= 1
        let dashGen = dashboardReloadGeneration
        do {
            let loadedDashboard = try await client.fetchDashboard(botId: botId)
            guard dashboardReloadGeneration == dashGen,
                  activeBotId == botId,
                  activeHostId == hostId,
                  activeAuthContextKey == authKey else { return }
            dashboard = loadedDashboard
            dashboardRevoked = loadedDashboard.state == .revoked
            dashboardError = nil
        } catch {
            guard dashboardReloadGeneration == dashGen,
                  activeBotId == botId,
                  activeHostId == hostId,
                  activeAuthContextKey == authKey else { return }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            dashboardRevoked = BotDashboardMemoryPolicy.isRevokedError(error)
            dashboardError = BotDashboardMemoryPolicy.userFacingError(error)
        }
    }

    public func reloadMemory(
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return
        }
        memoryLoadGeneration &+= 1
        let memGen = memoryLoadGeneration
        let unauthorizedNotifier = UnauthorizedNotifier(onUnauthorized)
        await reloadMemoryInternal(
            memoryGen: memGen,
            botId: botId,
            hostId: hostId,
            authKey: authKey,
            client: client,
            recallClient: recallClient,
            unauthorizedNotifier: unauthorizedNotifier
        )
    }

    @MainActor
    private final class UnauthorizedNotifier {
        private var notified = false
        private let handler: (@MainActor () -> Void)?

        init(_ handler: (@MainActor () -> Void)?) {
            self.handler = handler
        }

        func notifyIfNeeded(_ error: Error) {
            guard !notified, case DomainError.unauthorized = error else { return }
            notified = true
            handler?()
        }
    }

    nonisolated private static func fetchResult<T: Sendable>(
        _ operation: @Sendable () async throws -> T
    ) async -> Result<T, Error> {
        do {
            return .success(try await operation())
        } catch {
            return .failure(error)
        }
    }

    private func reloadMemoryInternal(
        memoryGen: UInt64,
        botId: String,
        hostId: String,
        authKey: String,
        client: any BotDashboardMemoryClientProtocol,
        recallClient: (any ConversationRecallClientProtocol)?,
        unauthorizedNotifier: UnauthorizedNotifier
    ) async {
        let scopeFilter = memoryScopeFilter.trimmingCharacters(in: .whitespacesAndNewlines)
        let scopeRef = scopeFilter.isEmpty ? nil : scopeFilter
        let allowedProjectIds = activeAllowedProjectIds
        struct MemoryBatchOutcome {
            let items: [RecallMemory]
            let firstError: Error?
            let unauthorizedError: Error?
        }
        func fetchMemories() async -> MemoryBatchOutcome? {
            guard let recallClient else { return nil }
            if allowedProjectIds.isEmpty {
                switch await Self.fetchResult({ try await recallClient.listMemories(projectId: nil, excludeMemoryIds: []).items }) {
                case .success(let items):
                    return MemoryBatchOutcome(items: items, firstError: nil, unauthorizedError: nil)
                case .failure(let error):
                    let unauth: Error? = if case DomainError.unauthorized = error { error } else { nil }
                    return MemoryBatchOutcome(items: [], firstError: error, unauthorizedError: unauth)
                }
            }
            var merged: [RecallMemory] = []
            var seenIds: Set<String> = []
            var firstError: Error?
            var unauthorizedError: Error?
            for projectId in allowedProjectIds {
                do {
                    let list = try await recallClient.listMemories(projectId: projectId, excludeMemoryIds: [])
                    for item in list.items where seenIds.insert(item.memoryId).inserted {
                        merged.append(item)
                    }
                } catch {
                    if case DomainError.unauthorized = error, unauthorizedError == nil {
                        unauthorizedError = error
                    }
                    if firstError == nil {
                        firstError = error
                    }
                }
            }
            return MemoryBatchOutcome(items: merged, firstError: firstError, unauthorizedError: unauthorizedError)
        }
        func fetchAudit() async -> Result<RecallAuditListResponse, Error>? {
            guard let recallClient else { return nil }
            return await Self.fetchResult { try await recallClient.listAudit(limit: 30) }
        }
        async let notesTask = Self.fetchResult { try await client.listMemoryNotes(botId: botId, includeInactive: true) }
        async let packTask = Self.fetchResult { try await client.fetchMemoryPack(botId: botId, scopeRef: scopeRef) }
        async let memoriesTask = fetchMemories()
        async let auditTask = fetchAudit()

        let notesResult = await notesTask
        let packResult = await packTask
        let memoriesResult = await memoriesTask
        let auditResult = await auditTask

        guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
        switch notesResult {
        case .success(let notes):
            memoryNotes = notes
            memoryError = nil
        case .failure(let error):
            unauthorizedNotifier.notifyIfNeeded(error)
            guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
            memoryError = BotDashboardMemoryPolicy.userFacingError(error)
        }

        guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
        switch packResult {
        case .success(let pack):
            memoryPack = pack
        case .failure(let error):
            unauthorizedNotifier.notifyIfNeeded(error)
            guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
            if memoryError == nil {
                memoryError = BotDashboardMemoryPolicy.userFacingError(error)
            }
        }

        guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
        guard let memoriesResult, let auditResult else {
            globalApprovedMemories = []
            recallAuditEntries = []
            globalRecallNotice = "승인된 전역 기억과 감사 기록을 조회할 연결이 없습니다."
            return
        }

        if let unauth = memoriesResult.unauthorizedError {
            unauthorizedNotifier.notifyIfNeeded(unauth)
            guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
        }
        globalApprovedMemories = memoriesResult.items
        if let displayError = memoriesResult.unauthorizedError ?? memoriesResult.firstError {
            globalRecallNotice = canMutate
                ? BotDashboardMemoryPolicy.userFacingError(displayError)
                : "보기 전용 연결에서는 전역 승인 기억 조회가 서버 정책으로 차단됩니다."
        } else {
            globalRecallNotice = nil
        }

        guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
        switch auditResult {
        case .success(let audit):
            recallAuditEntries = audit.items
        case .failure(let error):
            unauthorizedNotifier.notifyIfNeeded(error)
            guard isCurrentMemoryLoad(gen: memoryGen, botId: botId, hostId: hostId, authKey: authKey) else { return }
            recallAuditEntries = []
        }
    }

    public func applyStarterQuestion(
        _ question: BotDashboardStarterQuestion,
        currentDraft: String,
        mode: BotDashboardDraftMode,
        explicitReplace: Bool,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> BotDashboardStarterDraftResult? {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 초안을 반영할 수 없습니다."
            return nil
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            mutationError = "연결된 Nara가 없어 시작 질문을 초안에 반영할 수 없습니다."
            return nil
        }
        guard !isMutating else { return nil }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let result = try await client.applyStarterDraft(
                botId: botId,
                questionId: question.questionId,
                prompt: question.prompt,
                currentDraft: currentDraft,
                mode: mode,
                explicitReplace: explicitReplace
            )
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return nil
            }
            actionNotice = result.preservedExistingDraft
                ? "기존 초안을 유지한 채 질문을 아래에 추가했습니다. 전송은 직접 눌러 주세요."
                : "질문을 입력창 초안에 채웠습니다. 자동 전송되지 않습니다."
            return result
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return nil
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return nil
        }
    }

    @discardableResult
    public func createDashboardPreview(
        goal: String,
        milestoneTitle: String,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 대시보드 미리보기를 만들 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            mutationError = "연결된 Nara가 없어 미리보기를 만들 수 없습니다."
            return false
        }
        let cleanGoal = goal.trimmingCharacters(in: .whitespacesAndNewlines)
        let cleanMilestone = milestoneTitle.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleanGoal.isEmpty, !cleanMilestone.isEmpty else {
            mutationError = "목표와 첫 번째 단계 제목을 모두 입력해 주세요."
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let existingMilestones = dashboard?.effectiveMilestones ?? []
            let nextMilestones: [BotDashboardMilestone]
            if existingMilestones.isEmpty {
                nextMilestones = [
                    BotDashboardMilestone(
                        milestoneId: "ms-1",
                        title: cleanMilestone,
                        status: .planned
                    )
                ]
            } else {
                nextMilestones = existingMilestones.enumerated().map { index, item in
                    BotDashboardMilestone(
                        milestoneId: item.milestoneId,
                        title: index == 0 ? cleanMilestone : item.title,
                        status: item.status == .completed ? .inProgress : item.status,
                        evidenceLinks: item.evidenceLinks,
                        codingComplete: false,
                        completionTruth: item.completionTruth
                    )
                }
            }
            _ = try await client.previewDashboard(botId: botId, goal: cleanGoal, milestones: nextMilestones)
            let refreshed = try await client.fetchDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = refreshed
            dashboardRevoked = refreshed.state == .revoked
            actionNotice = "대시보드 미리보기를 저장했습니다. 소유자 확정 전에는 실행 승인으로 쓰이지 않습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func confirmDashboardPreview(
        _ preview: BotDashboardPreview,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 대시보드를 확정할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            mutationError = "연결된 Nara가 없어 대시보드를 확정할 수 없습니다."
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        let reqId = confirmRequestId(for: preview.previewSha256)
        do {
            let outcome = try await client.confirmDashboard(
                botId: botId,
                input: BotDashboardConfirmInput(
                    previewSha256: preview.previewSha256,
                    requestId: reqId
                )
            )
            let refreshed = try await client.fetchDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = refreshed
            confirmRequestIdByPreviewSha.removeValue(forKey: preview.previewSha256)
            actionNotice = outcome.idempotentReplay
                ? "이미 확정된 대시보드(v\(outcome.confirmedVersion))입니다. 중복 실행되지 않았습니다."
                : "대시보드 v\(outcome.confirmedVersion)을 확정했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func updateDecisionStatus(
        item: BotDashboardDecisionItem,
        to status: BotDashboardDecisionStatus,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 결정 항목을 변경할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let latest = try await client.fetchDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            let matches = latest.decisionItems.indices.filter { Self.isShown(latest.decisionItems[$0], as: item) }
            guard matches.count == 1, let position = matches.first else {
                dashboard = latest
                mutationError = Self.whyDecisionWasNotChanged(shown: item, latest: latest.decisionItems)
                return false
            }
            guard canMutate else {
                dashboard = latest
                mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 결정 항목을 변경할 수 없습니다."
                return false
            }
            let updatedItems = latest.decisionItems.enumerated().map { index, existing in
                index == position
                    ? BotDashboardDecisionItem(
                        itemId: existing.itemId,
                        title: existing.title,
                        reason: existing.reason,
                        status: status,
                        evidenceLinks: existing.evidenceLinks,
                        updatedAt: existing.updatedAt
                    )
                    : existing
            }
            do {
                _ = try await client.updateDecisions(
                    botId: botId, items: updatedItems, expectedVersion: latest.decisionsVersion
                )
            } catch where BotDecisionConflict.matches(error) {
                guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                    return false
                }
                await showDecisionsAgain(
                    botId: botId, client: client, onUnauthorized: onUnauthorized,
                    isCurrent: { self.isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) }
                )
                return false
            }
            let refreshed = try await client.fetchDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = refreshed
            actionNotice = "결정 항목을 '\(status.labelKo)' 상태로 반영했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    private func showDecisionsAgain(
        botId: String,
        client: any BotDashboardMemoryClientProtocol,
        onUnauthorized: (@MainActor () -> Void)?,
        isCurrent: @MainActor () -> Bool
    ) async {
        do {
            let latest = try await client.fetchDashboard(botId: botId)
            guard isCurrent() else { return }
            dashboard = latest
            mutationError = BotDecisionConflict.shownAgain
        } catch {
            guard isCurrent() else { return }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDecisionConflict.isLostOnTheWay(error)
                ? BotDecisionConflict.notReadAgain
                : BotDashboardMemoryPolicy.userFacingError(error)
        }
    }

    private static func isShown(_ item: BotDashboardDecisionItem, as shown: BotDashboardDecisionItem) -> Bool {
        item.status == shown.status && hasSameContent(item, as: shown)
    }

    private static func hasSameContent(_ item: BotDashboardDecisionItem, as shown: BotDashboardDecisionItem) -> Bool {
        item.itemId == shown.itemId && item.title == shown.title && item.reason == shown.reason
            && item.evidenceLinks == shown.evidenceLinks
    }

    private static func whyDecisionWasNotChanged(
        shown: BotDashboardDecisionItem, latest: [BotDashboardDecisionItem]
    ) -> String {
        let sameNumber = latest.filter { $0.itemId == shown.itemId }
        if sameNumber.isEmpty { return "그 사이 없어진 항목이에요. 목록을 새로 불러왔어요." }
        if sameNumber.contains(where: { isShown($0, as: shown) }) {
            return "내용까지 똑같은 항목이 둘 이상이라 어느 것인지 알 수 없어 바꾸지 않았어요. 컴퓨터에서 제목을 다르게 적어 새로 더하면 그 항목은 정할 수 있어요."
        }
        if sameNumber.contains(where: { hasSameContent($0, as: shown) }) || sameNumber.allSatisfy({ $0.status != shown.status }) {
            return "그 사이 정해졌거나 상태가 바뀐 항목이에요. 목록을 새로 불러왔어요."
        }
        return "그 사이 내용이 바뀐 항목이에요. 새 내용을 보고 다시 눌러 주세요."
    }

    @discardableResult
    public func deleteDashboard(
        expectedBotId: String? = nil,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 대시보드를 삭제할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        if let expectedBotId, expectedBotId != botId {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let next = try await client.deleteDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = next
            actionNotice = "대시보드를 삭제했습니다. 필요하면 복원할 수 있습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func restoreDashboard(
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 대시보드를 복원할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let next = try await client.restoreDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = next
            dashboardRevoked = false
            actionNotice = "삭제된 대시보드를 복원했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func revokeDashboard(
        expectedBotId: String? = nil,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            mutationError = mutationDisabledReason ?? "보기 전용 연결에서는 대시보드를 철회할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        if let expectedBotId, expectedBotId != botId {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        mutationError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            try await client.revokeDashboard(botId: botId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            dashboard = nil
            dashboardRevoked = true
            dashboardError = "대시보드 접근이 철회되어 열거나 변경할 수 없습니다."
            actionNotice = "대시보드 접근을 영구 철회했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            mutationError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func openPageBundle(
        pageId: String,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            pageBundleError = "연결된 Nara가 없어 문서를 불러올 수 없습니다."
            return false
        }
        pageBundleGeneration &+= 1
        let gen = pageBundleGeneration
        isLoadingPageBundle = true
        selectedPageBundle = nil
        pageBundleError = nil
        defer {
            if pageBundleGeneration == gen {
                isLoadingPageBundle = false
            }
        }
        do {
            let bundle = try await client.fetchPageBundle(botId: botId, pageId: pageId)
            guard pageBundleGeneration == gen,
                  activeBotId == botId,
                  activeHostId == hostId,
                  activeAuthContextKey == authKey else {
                return false
            }
            selectedPageBundle = bundle
            return true
        } catch {
            guard pageBundleGeneration == gen,
                  activeBotId == botId,
                  activeHostId == hostId,
                  activeAuthContextKey == authKey else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            pageBundleError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    struct PageCheck {
        let opening: UInt64
        let sequence: UInt64
    }

    func beginPageCheck() -> PageCheck {
        pageCheckSequence &+= 1
        return PageCheck(opening: pageBundleGeneration, sequence: pageCheckSequence)
    }

    func isSameOpening(_ check: PageCheck) -> Bool {
        check.opening == pageBundleGeneration
    }

    func isLatestCheck(_ check: PageCheck) -> Bool {
        isSameOpening(check) && check.sequence == pageCheckSequence
    }

    func refreshPageBundle(_ bundle: BotPageBundleResponse, for check: PageCheck) {
        guard isSameOpening(check), check.sequence == pageCheckSequence,
              selectedPageBundle?.page.pageId == bundle.page.pageId else { return }
        selectedPageBundle = bundle
    }

    func hidePageBundle(pageId: String, reason: String) {
        guard selectedPageBundle?.page.pageId == pageId else { return }
        pageBundleGeneration &+= 1
        selectedPageBundle = nil
        pageBundleError = reason
    }

    @discardableResult
    public func revokePage(
        pageId: String,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            pagesError = mutationDisabledReason ?? "보기 전용 연결에서는 문서를 철회할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        pagesError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            try await client.revokePage(botId: botId, pageId: pageId)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            if selectedPageBundle?.page.pageId == pageId {
                selectedPageBundle = nil
                pageBundleError = "철회된 문서입니다. 재접근이 거절되었습니다."
            }
            let revokedTimestamp = Int64(Date().timeIntervalSince1970 * 1000)
            pages = pages.map { page in
                page.pageId == pageId
                    ? BotPageSummary(
                        pageId: page.pageId,
                        botId: page.botId,
                        ownerId: page.ownerId,
                        title: page.title,
                        sourceKind: page.sourceKind,
                        currentVersion: page.currentVersion,
                        approvedVersion: page.approvedVersion,
                        visibility: page.visibility,
                        allowedReaders: page.allowedReaders,
                        compiledSha256: page.compiledSha256,
                        compilerVersion: page.compilerVersion,
                        expiresAt: page.expiresAt,
                        revokedAt: page.revokedAt ?? revokedTimestamp,
                        createdAt: page.createdAt,
                        updatedAt: revokedTimestamp
                    )
                    : page
            }
            actionNotice = "문서 접근을 철회했습니다. 이후 재열람은 거절됩니다."
            do {
                let refreshed = try await client.listPages(botId: botId)
                guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                    return true
                }
                pages = refreshed
            } catch {
                guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                    return true
                }
                notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
                pagesError = BotDashboardMemoryPolicy.userFacingError(error)
            }
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            pagesError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func createMemoryNote(
        _ input: BotMemoryCreateInput,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            memoryError = mutationDisabledReason ?? "보기 전용 연결에서는 봇 기억을 추가할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        memoryError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let created = try await client.createMemoryNote(botId: botId, input: input)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            await reloadMemory(client: client, recallClient: recallClient, onUnauthorized: onUnauthorized)
            actionNotice = "봇 기억 '\(created.title)'을 저장했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            memoryError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    func editTarget(_ edit: BotMemoryNoteEdit) -> BotMemoryEditTarget {
        edit.target(in: memoryNotes, botId: activeBotId)
    }

    @discardableResult
    public func updateMemoryNote(
        _ edit: BotMemoryNoteEdit,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            memoryError = mutationDisabledReason ?? "보기 전용 연결에서는 기억을 수정할 수 없습니다."
            return false
        }
        if let message = editTarget(edit).blockedMessageKo {
            memoryError = message
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        memoryError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            let updated = try await client.updateMemoryNote(
                botId: botId,
                noteId: edit.base.noteId,
                input: edit.input
            )
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            await reloadMemory(client: client, recallClient: recallClient, onUnauthorized: onUnauthorized)
            actionNotice = "봇 기억 '\(updated.title)'을 수정했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            if BotDashboardMemoryPolicy.isMemoryConflict(error) {
                await reloadMemory(client: client, recallClient: recallClient, onUnauthorized: onUnauthorized)
            }
            memoryError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func approveMemoryProposal(
        _ note: BotMemoryNote,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            memoryError = mutationDisabledReason ?? "보기 전용 연결에서는 기억 제안을 승인할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        memoryError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            _ = try await client.approveMemoryProposal(
                botId: botId,
                noteId: note.noteId,
                input: BotMemoryApproveInput(
                    expectedRev: note.rev,
                    expectedBodySha256: note.bodySha256,
                    pinned: note.pinned,
                    priority: note.priority,
                    scopeRef: note.scopeRef
                )
            )
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            await reloadMemory(client: client, recallClient: recallClient, onUnauthorized: onUnauthorized)
            actionNotice = "기억 제안 '\(note.title)'을 승인했습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            memoryError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func forgetMemoryNote(
        _ note: BotMemoryNote,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Bool {
        guard canMutate else {
            memoryError = mutationDisabledReason ?? "보기 전용 연결에서는 기억을 철회할 수 없습니다."
            return false
        }
        guard let botId = activeBotId,
              let hostId = activeHostId,
              let authKey = activeAuthContextKey,
              let client else {
            return false
        }
        guard !isMutating else { return false }
        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        memoryError = nil
        actionNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }
        do {
            try await client.forgetMemoryNote(botId: botId, noteId: note.noteId, expectedRev: note.rev)
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            await reloadMemory(client: client, recallClient: recallClient, onUnauthorized: onUnauthorized)
            actionNotice = "기억 '\(note.title)'을 철회했습니다. 복원 후에도 승인 없이 다시 주입되지 않습니다."
            return true
        } catch {
            guard isCurrentMutation(gen: mutGen, botId: botId, hostId: hostId, authKey: authKey) else {
                return false
            }
            notifyUnauthorizedIfNeeded(error, onUnauthorized: onUnauthorized)
            memoryError = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    private func isCurrentLoad(gen: UInt64, botId: String, hostId: String, authKey: String) -> Bool {
        loadGeneration == gen
            && activeBotId == botId
            && activeHostId == hostId
            && activeAuthContextKey == authKey
    }

    private func isCurrentMemoryLoad(gen: UInt64, botId: String, hostId: String, authKey: String) -> Bool {
        memoryLoadGeneration == gen
            && activeBotId == botId
            && activeHostId == hostId
            && activeAuthContextKey == authKey
    }

    private func isCurrentMutation(gen: UInt64, botId: String, hostId: String, authKey: String) -> Bool {
        mutationGeneration == gen
            && activeBotId == botId
            && activeHostId == hostId
            && activeAuthContextKey == authKey
    }

    private func notifyUnauthorizedIfNeeded(_ error: Error, onUnauthorized: (@MainActor () -> Void)?) {
        if case DomainError.unauthorized = error {
            onUnauthorized?()
        }
    }
}

public struct BotDashboardSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let botId: String
    private let botName: String
    private let hostId: String?
    private let authContextKey: String?
    private let canMutate: Bool
    private let mutationDisabledReason: String?
    private let currentDraft: String
    private let client: (any BotDashboardMemoryClientProtocol)?
    private let recallClient: (any ConversationRecallClientProtocol)?
    private let onApplyDraft: (String) -> Void
    private let onNavigateEvidence: (BotDashboardEvidenceLink) -> Void
    private let onOpenWorkspaceTab: (BotDetailWorkspaceTab, String?) -> Void
    private let onOpenSettings: (() -> Void)?
    private let onUnauthorized: (@MainActor () -> Void)?
    private let onRefreshCards: (() -> Void)?
    @Bindable private var viewModel: BotDashboardMemoryViewModel
    @State private var isExpanded = true
    @ScaledMetric(relativeTo: .subheadline) private var titleWidth: CGFloat = 80
    @State private var showingPreviewSheet = false
    @State private var previewGoalDraft = ""
    @State private var previewMilestoneDraft = ""
    @State private var pendingConfirmation: BotDashboardLifecycleConfirmation?

    public init(
        botId: String,
        botName: String,
        hostId: String?,
        authContextKey: String? = nil,
        canMutate: Bool,
        mutationDisabledReason: String?,
        currentDraft: String,
        viewModel: BotDashboardMemoryViewModel,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onApplyDraft: @escaping (String) -> Void,
        onNavigateEvidence: @escaping (BotDashboardEvidenceLink) -> Void,
        onOpenWorkspaceTab: @escaping (BotDetailWorkspaceTab, String?) -> Void,
        onOpenSettings: (() -> Void)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onRefreshCards: (() -> Void)? = nil
    ) {
        self.onRefreshCards = onRefreshCards
        self.botId = botId
        self.botName = botName
        self.hostId = hostId
        self.authContextKey = authContextKey
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.currentDraft = currentDraft
        self.viewModel = viewModel
        self.client = client
        self.recallClient = recallClient
        self.onApplyDraft = onApplyDraft
        self.onNavigateEvidence = onNavigateEvidence
        self.onOpenWorkspaceTab = onOpenWorkspaceTab
        self.onOpenSettings = onOpenSettings
        self.onUnauthorized = onUnauthorized
    }

    private func dashboardToggle(_ dashboard: BotDashboardSnapshot?, palette: AgentFlowPalette) -> some View {
        Button {
            isExpanded.toggle()
        } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("봇 대시보드 · 기억")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .frame(idealWidth: titleWidth, alignment: .leading)
                if let dashboard {
                    StatusPill(text: dashboard.state.labelKo, tone: dashboard.state.tone)
                } else if viewModel.dashboardRevoked {
                    StatusPill(text: "철회됨", tone: .refusal)
                }
                Spacer(minLength: 0)
                Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
            }
            .frame(minHeight: 44)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("bot-dashboard-toggle")
    }

    private func workspaceButton(_ palette: AgentFlowPalette) -> some View {
        Button {
            onOpenWorkspaceTab(.memory, nil)
        } label: {
            Text("기억 · 말투 · 문서")
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg2)
                .frame(minHeight: AgentFlowComponentSize.controlMd)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("bot-open-detail-workspace")
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let dashboard = viewModel.dashboard

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            ViewThatFits(in: .horizontal) {
                HStack(spacing: AgentFlowSpace.u2) {
                    dashboardToggle(dashboard, palette: palette)
                    workspaceButton(palette)
                }
                VStack(alignment: .leading, spacing: 0) {
                    dashboardToggle(dashboard, palette: palette)
                    workspaceButton(palette)
                }
            }

            if isExpanded {
                if let notice = viewModel.actionNotice {
                    InlineNotice(tone: .done, icon: "checkmark.circle", title: "반영됨", detail: notice)
                }
                if let mutationError = viewModel.mutationError {
                    RefusalNoticeBanner(title: "대시보드 변경 거절", detail: mutationError) {
                        viewModel.mutationError = nil
                    }
                }
                if let dashboardError = viewModel.dashboardError {
                    RefusalNoticeBanner(
                        title: viewModel.dashboardRevoked ? "대시보드 접근 철회됨" : "대시보드 불러오기 실패",
                        detail: dashboardError
                    )
                }

                if viewModel.isLoading && dashboard == nil {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u2)
                } else if let dashboard {
                    dashboardBody(dashboard, palette: palette)
                }

                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    Button("기억(\(viewModel.memoryNotes.count))") {
                        onOpenWorkspaceTab(.memory, nil)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("bot-dashboard-open-memory")

                    Button(viewModel.tone == nil ? "말투 미설정" : "말투 · \(viewModel.tone?.fileName ?? "tone.md")") {
                        onOpenWorkspaceTab(.tone, nil)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("bot-dashboard-open-tone")

                    Button("생성 문서(\(viewModel.pages.count))") {
                        onOpenWorkspaceTab(.pages, nil)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("bot-dashboard-open-pages")

                    Button("새로고침") {
                        onRefreshCards?()
                        Task {
                            await viewModel.loadAll(
                                botId: botId,
                                hostId: hostId,
                                authContextKey: authContextKey,
                                canMutate: canMutate,
                                mutationDisabledReason: mutationDisabledReason,
                                client: client,
                                recallClient: recallClient,
                                onUnauthorized: onUnauthorized
                            )
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(viewModel.isLoading)
                    .accessibilityIdentifier("bot-dashboard-refresh")
                }

                if !canMutate {
                    Text(mutationDisabledReason ?? "보기 전용 연결에서는 대시보드·기억·말투를 조회만 할 수 있습니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("bot-dashboard-readonly-reason")
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .sheet(isPresented: $showingPreviewSheet) {
            NaraSheet(
                title: "대시보드 미리보기 만들기",
                onClose: { showingPreviewSheet = false }
            ) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    NaraForm(saveTitle: nil) {
                        TextField("봇 목표", text: $previewGoalDraft)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .accessibilityIdentifier("bot-dashboard-preview-goal-field")
                        TextField("첫 마일스톤 제목", text: $previewMilestoneDraft)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .frame(minHeight: AgentFlowComponentSize.controlMd)
                            .accessibilityIdentifier("bot-dashboard-preview-milestone-field")
                        Text(BotDashboardMemoryPolicy.previewNotApprovalNoticeKo)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg3)
                    }
                    Button("미리보기 저장") {
                        let goal = previewGoalDraft
                        let milestone = previewMilestoneDraft
                        Task {
                            let ok = await viewModel.createDashboardPreview(
                                goal: goal,
                                milestoneTitle: milestone,
                                client: client,
                                onUnauthorized: onUnauthorized
                            )
                            if ok {
                                showingPreviewSheet = false
                            }
                        }
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(
                        !canMutate
                            || viewModel.isMutating
                            || previewGoalDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            || previewMilestoneDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    )
                    .accessibilityIdentifier("bot-dashboard-preview-submit")
                }
            }
        }
        .alert(
            confirmationTitle(for: pendingConfirmation),
            isPresented: Binding(
                get: { pendingConfirmation != nil },
                set: { if !$0 { pendingConfirmation = nil } }
            ),
            presenting: pendingConfirmation
        ) { action in
            switch action {
            case .confirmPreview(let preview):
                Button("소유자 확정") {
                    pendingConfirmation = nil
                    Task {
                        await viewModel.confirmDashboardPreview(
                            preview,
                            client: client,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                Button("취소", role: .cancel) { pendingConfirmation = nil }
            case .deleteDashboard(let capturedBotId):
                Button("대시보드 삭제") {
                    pendingConfirmation = nil
                    Task {
                        await viewModel.deleteDashboard(
                            expectedBotId: capturedBotId,
                            client: client,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                Button("취소", role: .cancel) { pendingConfirmation = nil }
            case .revokeDashboard(let capturedBotId):
                Button("접근 영구 철회") {
                    pendingConfirmation = nil
                    Task {
                        await viewModel.revokeDashboard(
                            expectedBotId: capturedBotId,
                            client: client,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                Button("취소", role: .cancel) { pendingConfirmation = nil }
            case .updateDecision(let item, let targetStatus):
                Button("\(targetStatus.labelKo) 처리") {
                    pendingConfirmation = nil
                    Task {
                        await viewModel.updateDecisionStatus(
                            item: item,
                            to: targetStatus,
                            client: client,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                Button("취소", role: .cancel) { pendingConfirmation = nil }
            case .replaceDraft(let question):
                Button("기존 초안 덮어쓰기") {
                    pendingConfirmation = nil
                    Task {
                        if let result = await viewModel.applyStarterQuestion(
                            question,
                            currentDraft: currentDraft,
                            mode: .replace,
                            explicitReplace: true,
                            client: client,
                            onUnauthorized: onUnauthorized
                        ) {
                            onApplyDraft(result.draft)
                        }
                    }
                }
                Button("아래에 이어 붙이기") {
                    pendingConfirmation = nil
                    Task {
                        if let result = await viewModel.applyStarterQuestion(
                            question,
                            currentDraft: currentDraft,
                            mode: .append,
                            explicitReplace: false,
                            client: client,
                            onUnauthorized: onUnauthorized
                        ) {
                            onApplyDraft(result.draft)
                        }
                    }
                }
                Button("취소", role: .cancel) { pendingConfirmation = nil }
            }
        } message: { action in
            Text(confirmationMessage(for: action))
        }
    }

    @ViewBuilder
    private func dashboardBody(_ dashboard: BotDashboardSnapshot, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            InlineNotice(
                tone: .idle,
                icon: "checkmark.seal",
                title: "봇 단계 · 코딩 완료 분리",
                detail: BotDashboardMemoryPolicy.codingCompletionBoundaryNoticeKo
            )
            .accessibilityIdentifier("bot-dashboard-coding-boundary")

            if dashboard.state == .deleted {
                InlineNotice(
                    tone: .needs,
                    icon: "trash",
                    title: "대시보드가 삭제된 상태입니다",
                    detail: "복원하면 이전에 확정된 대시보드(v\(dashboard.confirmedVersion))를 다시 볼 수 있습니다."
                )
                Button("대시보드 복원") {
                    Task {
                        await viewModel.restoreDashboard(client: client, onUnauthorized: onUnauthorized)
                    }
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!canMutate || viewModel.isMutating || !dashboard.canRestore)
                .accessibilityIdentifier("bot-dashboard-restore-button")
            } else {
                if dashboard.state == .empty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("\(botName)의 저장된 대시보드가 아직 없습니다.")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        Text("아래 시작 질문은 입력창 초안만 채우며 자동 전송되지 않습니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .accessibilityIdentifier("bot-dashboard-empty-state")
                }

                if !dashboard.starterQuestions.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("시작 질문 · 초안 채우기")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                            ForEach(dashboard.starterQuestions) { question in
                                Button {
                                    if currentDraft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                                        Task {
                                            if let result = await viewModel.applyStarterQuestion(
                                                question,
                                                currentDraft: currentDraft,
                                                mode: .append,
                                                explicitReplace: false,
                                                client: client,
                                                onUnauthorized: onUnauthorized
                                            ) {
                                                onApplyDraft(result.draft)
                                            }
                                        }
                                    } else {
                                        pendingConfirmation = .replaceDraft(question: question)
                                    }
                                } label: {
                                    Text(question.label)
                                        .font(AgentFlowFont.xxs.weight(.medium))
                                        .foregroundStyle(palette.fg)
                                        .padding(.horizontal, AgentFlowSpace.u2_5)
                                        .frame(minHeight: 44)
                                        .background(
                                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                                .fill(palette.s2)
                                        )
                                }
                                .buttonStyle(TactileCardButtonStyle())
                                .disabled(!canMutate || viewModel.isMutating)
                                .accessibilityIdentifier("bot-starter-question-\(question.questionId)")
                            }
                        }
                    }
                }

                if let preview = dashboard.preview {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        InlineNotice(
                            tone: .needs,
                            icon: "eye",
                            title: "확정 대기 미리보기",
                            detail: BotDashboardMemoryPolicy.previewNotApprovalNoticeKo
                        )
                        Text("미리보기 목표: \(preview.goal)")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        Button("미리보기 소유자 확정") {
                            pendingConfirmation = .confirmPreview(preview)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-dashboard-confirm-preview")
                    }
                    .padding(AgentFlowSpace.u2_5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                            .fill(palette.s2)
                    )
                }

                if !dashboard.effectiveGoal.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack(spacing: AgentFlowSpace.u2) {
                            Text("목표")
                                .font(AgentFlowFont.xxs.weight(.semibold))
                                .foregroundStyle(palette.fg2)
                            if dashboard.confirmedVersion > 0 {
                                KindTag("v\(dashboard.confirmedVersion)")
                            }
                            StatusPill(text: dashboard.freshness.labelKo, tone: dashboard.freshness.tone)
                                .accessibilityIdentifier("bot-dashboard-freshness")
                        }
                        Text(dashboard.effectiveGoal)
                            .font(AgentFlowFont.ui)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                if !dashboard.metrics.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("핵심 지표")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        ForEach(dashboard.metrics) { metric in
                            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                    Text(metric.label)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .fixedSize(horizontal: false, vertical: true)
                                    if let diag = metric.diagnostic, !diag.isEmpty {
                                        Text(diag)
                                            .font(AgentFlowFont.xxxs)
                                            .foregroundStyle(palette.fg3)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                                Spacer(minLength: 0)
                                VStack(alignment: .trailing, spacing: AgentFlowSpace.u0_5) {
                                    Text(metric.formattedValueKo)
                                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                                        .foregroundStyle(metric.valueState == .known ? palette.fg : palette.fg3)
                                    HStack(spacing: AgentFlowSpace.u1) {
                                        if metric.valueState == .known && metric.isZero {
                                            KindTag("0값")
                                        }
                                        StatusPill(text: metric.freshness.labelKo, tone: metric.freshness.tone)
                                    }
                                }
                            }
                            .padding(AgentFlowSpace.u2_5)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(palette.s2)
                            )
                            .accessibilityIdentifier("bot-dashboard-metric-\(metric.metricId)")
                        }
                    }
                }

                if !dashboard.effectiveMilestones.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("단계 · 근거 원문")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        ForEach(dashboard.effectiveMilestones) { milestone in
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    StatusPill(text: milestone.status.labelKo, tone: milestone.status.tone)
                                    Text(milestone.title)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                if !milestone.evidenceLinks.isEmpty {
                                    evidenceLinksRow(milestone.evidenceLinks, palette: palette)
                                }
                            }
                            .padding(AgentFlowSpace.u2_5)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(palette.s2)
                            )
                            .accessibilityIdentifier("bot-dashboard-milestone-\(milestone.milestoneId)")
                        }
                    }
                }

                if !dashboard.decisionItems.isEmpty {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                        Text("소유자 결정 항목")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg2)
                        ForEach(Array(dashboard.decisionItems.enumerated()), id: \.offset) { _, item in
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                                HStack(spacing: AgentFlowSpace.u2) {
                                    StatusPill(text: item.status.labelKo, tone: item.status.tone)
                                    Text(item.title)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                if !item.reason.isEmpty {
                                    Text(item.reason)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                                if !item.evidenceLinks.isEmpty {
                                    evidenceLinksRow(item.evidenceLinks, palette: palette)
                                }
                                if item.status == .open {
                                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                                        Button("결정 완료") {
                                            pendingConfirmation = .updateDecision(item: item, targetStatus: .resolved)
                                        }
                                        .buttonStyle(SurfaceSecondaryButtonStyle())
                                        .disabled(!canMutate || viewModel.isMutating)
                                        .accessibilityIdentifier("bot-dashboard-decision-resolve-\(item.itemId)")

                                        Button("보류·닫기") {
                                            pendingConfirmation = .updateDecision(item: item, targetStatus: .dismissed)
                                        }
                                        .buttonStyle(SurfaceSecondaryButtonStyle())
                                        .disabled(!canMutate || viewModel.isMutating)
                                        .accessibilityIdentifier("bot-dashboard-decision-dismiss-\(item.itemId)")
                                    }
                                }
                            }
                            .padding(AgentFlowSpace.u2_5)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                    .fill(palette.s2)
                            )
                        }
                    }
                }

                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    Button("미리보기 만들기") {
                        previewGoalDraft = dashboard.effectiveGoal
                        previewMilestoneDraft = dashboard.effectiveMilestones.first?.title ?? ""
                        showingPreviewSheet = true
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || viewModel.isMutating)
                    .accessibilityIdentifier("bot-dashboard-create-preview-button")

                    if dashboard.state != .empty {
                        Button("대시보드 삭제") {
                            pendingConfirmation = .deleteDashboard(botId: botId)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-dashboard-delete-button")

                        Button("접근 철회") {
                            pendingConfirmation = .revokeDashboard(botId: botId)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-dashboard-revoke-button")
                    }
                }
            }
        }
    }

    private func evidenceLinksRow(_ links: [BotDashboardEvidenceLink], palette: AgentFlowPalette) -> some View {
        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
            ForEach(links) { link in
                Button {
                    onNavigateEvidence(link)
                } label: {
                    HStack(spacing: AgentFlowSpace.u1) {
                        Image(systemName: link.kind.systemImage)
                            .font(AgentFlowFont.xxxs)
                        Text(link.verified ? "\(link.kind.labelKo) · \(link.label)" : "근거 미확인 · \(link.label)")
                            .font(AgentFlowFont.xxxs.weight(.medium))
                            .lineLimit(1)
                    }
                    .foregroundStyle(link.verified ? palette.fg : palette.failed)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minHeight: 44)
                    .background(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                            .fill(palette.s1)
                    )
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("bot-evidence-link-\(link.kind.rawValue)-\(link.targetId)")
            }
        }
    }

    private func confirmationTitle(for action: BotDashboardLifecycleConfirmation?) -> String {
        switch action {
        case .confirmPreview:
            return "대시보드 미리보기를 확정할까요?"
        case .deleteDashboard:
            return "이 봇의 대시보드를 삭제할까요?"
        case .revokeDashboard:
            return "대시보드 접근을 영구 철회할까요?"
        case .updateDecision(_, let status):
            return "결정 항목을 '\(status.labelKo)' 상태로 바꿀까요?"
        case .replaceDraft:
            return "작성 중인 초안이 있습니다"
        case nil:
            return ""
        }
    }

    private func confirmationMessage(for action: BotDashboardLifecycleConfirmation) -> String {
        switch action {
        case .confirmPreview(let preview):
            return "목표 '\(preview.goal)'과 마일스톤을 소유자 권한으로 확정 저장합니다. 코딩 작업이 완료로 바뀌지는 않습니다."
        case .deleteDashboard:
            return "삭제한 대시보드는 나중에 복원할 수 있습니다."
        case .revokeDashboard:
            return "철회하면 모든 기기에서 대시보드 조회와 수정이 영구 거절됩니다."
        case .updateDecision(let item, _):
            return "'\(item.title)' 항목은 소유자 확인으로만 닫을 수 있습니다."
        case .replaceDraft:
            return "기존 초안을 덮어쓸지, 아래에 이어 붙일지 선택해 주세요. 선택해도 자동 전송되지 않습니다."
        }
    }
}

public struct BotDetailWorkspaceSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    private let botId: String
    private let botName: String
    private let canMutate: Bool
    private let mutationDisabledReason: String?
    private let client: (any BotDashboardMemoryClientProtocol)?
    private let recallClient: (any ConversationRecallClientProtocol)?
    private let onOpenSettings: (() -> Void)?
    private let onUnauthorized: (@MainActor () -> Void)?
    @Bindable private var viewModel: BotDashboardMemoryViewModel
    @State private var selectedTab: BotDetailWorkspaceTab
    @State private var memorySection: BotMemorySectionFilter = .all
    @State private var highlightedNoteId: String?
    @State private var editingNote: BotMemoryNote?
    @State private var showingAddMemorySheet = false
    @State private var newMemoryTitle = ""
    @State private var newMemoryBody = ""
    @State private var newMemorySourceRef = ""
    @State private var newMemoryScopeRef = ""
    @State private var newMemoryPinned = false
    @State private var viewingPageSummary: BotPageSummary?
    @State private var pendingConfirmation: BotWorkspaceConfirmation?

    public init(
        botId: String,
        botName: String,
        initialTab: BotDetailWorkspaceTab = .memory,
        highlightedNoteId: String? = nil,
        canMutate: Bool,
        mutationDisabledReason: String?,
        viewModel: BotDashboardMemoryViewModel,
        client: (any BotDashboardMemoryClientProtocol)?,
        recallClient: (any ConversationRecallClientProtocol)? = nil,
        onOpenSettings: (() -> Void)? = nil,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) {
        self.botId = botId
        self.botName = botName
        _selectedTab = State(initialValue: initialTab)
        _highlightedNoteId = State(initialValue: highlightedNoteId)
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.viewModel = viewModel
        self.client = client
        self.recallClient = recallClient
        self.onOpenSettings = onOpenSettings
        self.onUnauthorized = onUnauthorized
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            VStack(spacing: 0) {
                Picker("영역", selection: $selectedTab) {
                    ForEach(BotDetailWorkspaceTab.allCases) { tab in
                        Text(tab.rawValue).tag(tab)
                    }
                }
                .pickerStyle(.segmented)
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.vertical, AgentFlowSpace.u2_5)

                ScrollView {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        if !canMutate {
                            InlineNotice(
                                tone: .needs,
                                icon: "lock",
                                title: "조회 전용 상태",
                                detail: mutationDisabledReason ?? "보기 전용 연결에서는 변경 버튼이 비활성화됩니다."
                            )
                            .accessibilityIdentifier("bot-workspace-readonly-banner")
                        }

                        if let notice = viewModel.actionNotice {
                            InlineNotice(tone: .done, icon: "checkmark.circle", title: "완료", detail: notice)
                        }

                        switch selectedTab {
                        case .memory:
                            memoryTabContent(palette: palette)
                        case .tone:
                            toneTabContent(palette: palette)
                        case .pages:
                            pagesTabContent(palette: palette)
                        }
                    }
                    .padding(.horizontal, AgentFlowSpace.u4)
                    .padding(.top, AgentFlowSpace.u2)
                    .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
                }
            }
            .screenBackground(palette)
            .navigationTitle("\(botName) · 상세")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { dismiss() }
                }
            }
            .sheet(item: $editingNote) { note in
                BotMemoryEditSheet(note: note, viewModel: viewModel) { edit in
                    await viewModel.updateMemoryNote(
                        edit,
                        client: client,
                        recallClient: recallClient,
                        onUnauthorized: onUnauthorized
                    )
                }
            }
            .sheet(isPresented: $showingAddMemorySheet) {
                addMemorySheet
            }
            .sheet(item: $viewingPageSummary) { page in
                BotPageBundleViewerSheet(
                    botName: botName,
                    pageSummary: page,
                    canMutate: canMutate,
                    mutationDisabledReason: mutationDisabledReason,
                    viewModel: viewModel,
                    client: client,
                    onUnauthorized: onUnauthorized
                )
            }
            .alert(
                workspaceConfirmationTitle(pendingConfirmation),
                isPresented: Binding(
                    get: { pendingConfirmation != nil },
                    set: { if !$0 { pendingConfirmation = nil } }
                ),
                presenting: pendingConfirmation
            ) { action in
                switch action {
                case .revokePage(let page):
                    Button("문서 접근 철회") {
                        pendingConfirmation = nil
                        Task {
                            await viewModel.revokePage(
                                pageId: page.pageId,
                                client: client,
                                onUnauthorized: onUnauthorized
                            )
                        }
                    }
                    Button("취소", role: .cancel) { pendingConfirmation = nil }
                case .forgetMemory(let note):
                    Button("기억 철회") {
                        pendingConfirmation = nil
                        Task {
                            await viewModel.forgetMemoryNote(
                                note,
                                client: client,
                                recallClient: recallClient,
                                onUnauthorized: onUnauthorized
                            )
                        }
                    }
                    Button("취소", role: .cancel) { pendingConfirmation = nil }
                case .approveMemory(let note):
                    Button("소유자 승인") {
                        pendingConfirmation = nil
                        Task {
                            await viewModel.approveMemoryProposal(
                                note,
                                client: client,
                                recallClient: recallClient,
                                onUnauthorized: onUnauthorized
                            )
                        }
                    }
                    Button("취소", role: .cancel) { pendingConfirmation = nil }
                }
            } message: { action in
                Text(workspaceConfirmationMessage(action))
            }
        }
    }

    @ViewBuilder
    private func memoryTabContent(palette: AgentFlowPalette) -> some View {
        let graph = viewModel.memoryGraphSummary

        if let err = viewModel.memoryError {
            RefusalNoticeBanner(title: "봇 기억 오류", detail: err) {
                viewModel.memoryError = nil
            }
        }

        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                ForEach(BotMemorySectionFilter.allCases) { filter in
                    FilterChip(
                        title: filter.rawValue,
                        isSelected: memorySection == filter
                    ) {
                        memorySection = filter
                    }
                }
            }
        }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            TextField("기억 제목·내용·출처·범위 검색", text: $viewModel.memorySearchQuery)
                .font(AgentFlowFont.ui)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: 44)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                .accessibilityIdentifier("bot-memory-search-field")

            HStack(spacing: AgentFlowSpace.u2) {
                TextField("범위 필터", text: $viewModel.memoryScopeFilter)
                    .font(AgentFlowFont.xxs)
                    .padding(.horizontal, AgentFlowSpace.u2_5)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                    .accessibilityIdentifier("bot-memory-scope-field")

                Button("팩 재계산") {
                    Task {
                        await viewModel.reloadMemory(
                            client: client,
                            recallClient: recallClient,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .accessibilityIdentifier("bot-memory-reload-pack")
            }

            Toggle("철회·만료된 비활성 기억 함께 보기", isOn: $viewModel.includeInactiveMemory)
                .font(AgentFlowFont.xxs)
                .accessibilityIdentifier("bot-memory-include-inactive")
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()

        if memorySection == .all || memorySection == .botNotes {
            HStack {
                SectionHeading(text: "봇 전용 기억 (\(viewModel.filteredMemoryNotes.count))")
                Spacer(minLength: 0)
                Button("기억 추가") {
                    newMemoryTitle = ""
                    newMemoryBody = ""
                    newMemorySourceRef = ""
                    newMemoryScopeRef = ""
                    newMemoryPinned = false
                    showingAddMemorySheet = true
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .fixedSize(horizontal: true, vertical: false)
                .disabled(!canMutate || viewModel.isMutating)
                .accessibilityIdentifier("bot-memory-add-button")
            }

            if let pack = viewModel.memoryPack {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("다음 턴 주입 팩 · 세대 g\(pack.memoryGeneration)")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(
                        "포함 \(pack.notes.count)건 · 제외 \(pack.skippedNoteIds.count)건 · 예상 \(pack.estimatedTokens) 토큰"
                            + (pack.memoryTokenCap.map { " / 상한 \($0)" } ?? "")
                    )
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                }
                .padding(AgentFlowSpace.u2_5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("bot-memory-pack-summary")
            }

            if viewModel.filteredMemoryNotes.isEmpty {
                EmptyStateCard(
                    title: "표시할 봇 기억이 없습니다",
                    detail: "이 봇의 기억은 다른 봇과 범위가 분리되어 저장됩니다."
                )
            } else {
                ForEach(viewModel.filteredMemoryNotes) { note in
                    botMemoryNoteCard(note, palette: palette)
                }
            }
        }

        if memorySection == .all || memorySection == .globalApproved {
            HStack {
                SectionHeading(text: "전역 승인 기억 (\(viewModel.globalApprovedMemories.count))")
                Spacer(minLength: 0)
                if let onOpenSettings {
                    Button("승인 기억 관리") {
                        dismiss()
                        onOpenSettings()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .fixedSize(horizontal: true, vertical: false)
                }
            }
            if let notice = viewModel.globalRecallNotice {
                InlineNotice(tone: .idle, icon: "info.circle", title: "전역 승인 기억 안내", detail: notice)
            }
            if viewModel.globalApprovedMemories.isEmpty && viewModel.globalRecallNotice == nil {
                EmptyStateCard(
                    title: "승인된 전역 기억이 없습니다",
                    detail: "다른 범위의 기억이나 철회된 기억은 주입되지 않습니다."
                )
            } else if !viewModel.globalApprovedMemories.isEmpty {
                ForEach(viewModel.globalApprovedMemories) { mem in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            StatusPill(
                                text: mem.isActive ? "승인됨" : "철회·비활성",
                                tone: mem.isActive ? .done : .refusal
                            )
                            KindTag(mem.visibilityLabelKo)
                            if mem.pinned { KindTag("고정") }
                        }
                        Text("승인 기억 \(mem.memoryId)")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                        if let reason = mem.statusReason, !reason.isEmpty {
                            Text(reason)
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Text("출처 세션: \(mem.sourceSessionId) · 항목 \(mem.sourceItemId)")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg4)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
        }

        if memorySection == .all || memorySection == .graph {
            SectionHeading(text: "기억 출처 · 범위 그래프")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                    KindTag("봇 활성 \(graph.activeBotNoteCount)")
                    KindTag("승인 대기 \(graph.proposedBotNoteCount)")
                    if graph.quarantinedBotNoteCount > 0 {
                        KindTag("격리됨 \(graph.quarantinedBotNoteCount)")
                    }
                    KindTag("철회·비활성 \(graph.inactiveBotNoteCount)")
                    KindTag("팩 주입 \(graph.injectedPackNoteCount)")
                    KindTag("제외 \(graph.skippedPackNoteCount)")
                    KindTag("전역 승인 \(graph.globalApprovedCount)")
                }
                if !graph.distinctScopes.isEmpty {
                    Text("격리 범위: \(graph.distinctScopes.joined(separator: " · "))")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                ForEach(graph.edges) { edge in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            KindTag(edge.scopeLabel)
                            StatusPill(text: edge.injectionStateLabel, tone: edge.tone)
                        }
                        Text("\(edge.sourceLabel) → \(edge.targetTitle)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(AgentFlowSpace.u2)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                }
            }
            .padding(AgentFlowSpace.u3)
            .agentFlowCard()
            .accessibilityIdentifier("bot-memory-graph-card")
        }

        if memorySection == .all || memorySection == .audit {
            SectionHeading(text: "감사 기록 · 백업 복구 경계")
            InlineNotice(
                tone: .idle,
                icon: "shield.lefthalf.filled",
                title: "백업 복구 및 철회 보존 정책",
                detail: BotDashboardMemoryPolicy.backupRestoreBoundaryNoticeKo
            )
            .accessibilityIdentifier("bot-memory-backup-boundary")

            if viewModel.recallAuditEntries.isEmpty {
                EmptyStateCard(
                    title: "기록된 회상 감사 내역이 없습니다",
                    detail: "기억 승인·주입·철회 이벤트가 발생하면 여기에 기록됩니다."
                )
            } else {
                ForEach(viewModel.recallAuditEntries) { entry in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        HStack(spacing: AgentFlowSpace.u1_5) {
                            KindTag(entry.actionLabelKo)
                            KindTag(entry.decisionLabelKo)
                            Spacer(minLength: 0)
                            Text(entry.at)
                                .font(AgentFlowFont.monoXxs)
                                .foregroundStyle(palette.fg4)
                        }
                        let detailParts = [
                            entry.memoryId.map { "기억 \($0)" },
                            entry.sourceSessionId.map { "출처 \($0)" },
                            entry.targetSessionId.map { "대상 \($0)" },
                            entry.reasonCode
                        ].compactMap { $0 }.filter { !$0.isEmpty }
                        if !detailParts.isEmpty {
                            Text(detailParts.joined(separator: " · "))
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(AgentFlowSpace.u2_5)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
            }
        }
    }

    private func botMemoryNoteCard(_ note: BotMemoryNote, palette: AgentFlowPalette) -> some View {
        let isHighlighted = highlightedNoteId == note.noteId
        let effectiveStatus = note.effectiveStatus()
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                StatusPill(text: effectiveStatus.labelKo, tone: effectiveStatus.tone)
                KindTag(note.provenance.labelKo)
                if note.pinned { KindTag("고정") }
                if let scope = note.scopeRef, !scope.isEmpty {
                    KindTag("범위 · \(scope)")
                } else {
                    KindTag("봇 전용")
                }
                KindTag("r\(note.rev)")
            }
            Text(note.title)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            Text(note.body)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
            if let source = note.sourceRef, !source.isEmpty {
                Text("출처: \(source)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let runId = note.sourceRunId, !runId.isEmpty {
                Text("출처 실행: \(runId)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg3)
            }
            if effectiveStatus.canApprove || effectiveStatus.canForget {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    if effectiveStatus == .active {
                        Button("수정") {
                            viewModel.memoryError = nil
                            editingNote = note
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-memory-edit-\(note.noteId)")
                    }
                    if effectiveStatus.canApprove {
                        Button("소유자 승인") {
                            pendingConfirmation = .approveMemory(note)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-memory-approve-\(note.noteId)")
                    }
                    if effectiveStatus.canForget {
                        Button("기억 철회") {
                            pendingConfirmation = .forgetMemory(note)
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-memory-forget-\(note.noteId)")
                    }
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .overlay(
            RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous)
                .strokeBorder(isHighlighted ? palette.fg3 : Color.clear, lineWidth: AgentFlowBorder.focus)
        )
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("bot-memory-card-\(note.noteId)")
    }

    @ViewBuilder
    private func toneTabContent(palette: AgentFlowPalette) -> some View {
        InlineNotice(
            tone: .idle,
            icon: "text.bubble",
            title: "봇 말투 지침",
            detail: BotDashboardMemoryPolicy.toneNextTurnNoticeKo
        )

        if let toneError = viewModel.toneError {
            RefusalNoticeBanner(title: "말투 조회 오류", detail: toneError) {
                viewModel.toneError = nil
            }
        }

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let current = viewModel.tone {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    StatusPill(text: "적용 중", tone: .done)
                    Text("\(current.fileName) · \(current.bytes)B · sha \(String(current.sha256.prefix(10)))")
                        .font(AgentFlowFont.monoXxs)
                        .foregroundStyle(palette.fg3)
                }
                Text(current.content)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
                    .accessibilityIdentifier("bot-tone-content")
            } else {
                StatusPill(text: "미설정", tone: .idle)
            }
            InlineNotice(
                tone: .idle,
                icon: "lock",
                title: "모바일 변경 제한",
                detail: BotDashboardMemoryPolicy.toneMobileRestrictionKo
            )
            .accessibilityIdentifier("bot-tone-mobile-restriction")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }

    @ViewBuilder
    private func pagesTabContent(palette: AgentFlowPalette) -> some View {
        if let pagesError = viewModel.pagesError {
            RefusalNoticeBanner(title: "생성 문서 오류", detail: pagesError) {
                viewModel.pagesError = nil
            }
        }

        if viewModel.pages.isEmpty {
            EmptyStateCard(
                title: "생성된 문서가 없습니다",
                detail: "봇이 리포트·마크다운·HTML 문서를 생성하면 여기서 실제 저장본을 열고 검증할 수 있습니다."
            )
        } else {
            ForEach(viewModel.pages) { page in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        KindTag(page.sourceKindLabelKo)
                        KindTag("v\(page.currentVersion)")
                        StatusPill(
                            text: page.isRevoked ? "철회됨" : "열람 가능",
                            tone: page.isRevoked ? .refusal : .done
                        )
                    }
                    Text(page.title)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)
                    if !page.compiledSha256.isEmpty {
                        Text("sha256: \(String(page.compiledSha256.prefix(16)))")
                            .font(AgentFlowFont.monoXxs)
                            .foregroundStyle(palette.fg4)
                    }
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        Button("뷰어에서 열기") {
                            viewingPageSummary = page
                            Task {
                                await viewModel.openPageBundle(
                                    pageId: page.pageId,
                                    client: client,
                                    onUnauthorized: onUnauthorized
                                )
                            }
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .accessibilityIdentifier("bot-page-open-\(page.pageId)")

                        if !page.isRevoked {
                            Button("접근 철회") {
                                pendingConfirmation = .revokePage(page)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(!canMutate || viewModel.isMutating)
                            .accessibilityIdentifier("bot-page-revoke-\(page.pageId)")
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
        }
    }

    private var addMemorySheet: some View {
        NaraSheet(
            title: "봇 기억 추가",
            onClose: { showingAddMemorySheet = false }
        ) {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                NaraForm(saveTitle: nil) {
                    TextField("제목", text: $newMemoryTitle)
                        .font(AgentFlowFont.body)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .accessibilityIdentifier("bot-memory-create-title")
                    TextField("내용", text: $newMemoryBody, axis: .vertical)
                        .font(AgentFlowFont.body)
                        .lineLimit(3...8)
                        .accessibilityIdentifier("bot-memory-create-body")
                    TextField("출처 참조 (선택, 예: session:s-1)", text: $newMemorySourceRef)
                        .font(AgentFlowFont.body)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                    TextField("범위 제한 (선택)", text: $newMemoryScopeRef)
                        .font(AgentFlowFont.body)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                    NaraFormRow(label: "상단 고정") {
                        Toggle("상단 고정", isOn: $newMemoryPinned)
                            .labelsHidden()
                    }
                }
                Button("저장") {
                    let input = BotMemoryCreateInput(
                        title: newMemoryTitle,
                        body: newMemoryBody,
                        pinned: newMemoryPinned,
                        priority: 0,
                        sourceRef: newMemorySourceRef,
                        scopeRef: newMemoryScopeRef
                    )
                    Task {
                        let ok = await viewModel.createMemoryNote(
                            input,
                            client: client,
                            recallClient: recallClient,
                            onUnauthorized: onUnauthorized
                        )
                        if ok {
                            showingAddMemorySheet = false
                        }
                    }
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(
                    !canMutate
                        || viewModel.isMutating
                        || newMemoryTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                        || newMemoryBody.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                )
                .accessibilityIdentifier("bot-memory-create-submit")
            }
        }
    }

    private func workspaceConfirmationTitle(_ action: BotWorkspaceConfirmation?) -> String {
        switch action {
        case .revokePage:
            return "생성 문서 접근을 철회할까요?"
        case .forgetMemory:
            return "이 봇 기억을 철회할까요?"
        case .approveMemory:
            return "제안된 기억을 소유자 승인할까요?"
        case nil:
            return ""
        }
    }

    private func workspaceConfirmationMessage(_ action: BotWorkspaceConfirmation) -> String {
        switch action {
        case .revokePage(let page):
            return "'\(page.title)' 문서 접근을 철회하면 재시작 후에도 뷰어 재접근이 거절됩니다."
        case .forgetMemory(let note):
            return "'\(note.title)' 기억에 철회 표식이 남아 복원·검색·다음 턴 입력에 다시 주입되지 않습니다."
        case .approveMemory(let note):
            return "'\(note.title)' 기억을 검증된 활성 기억으로 승인합니다."
        }
    }
}

public struct BotPageBundleViewerSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.dismiss) private var dismiss
    private let botName: String
    private let pageSummary: BotPageSummary
    private let canMutate: Bool
    private let mutationDisabledReason: String?
    private let client: (any BotDashboardMemoryClientProtocol)?
    private let onUnauthorized: (@MainActor () -> Void)?
    @Bindable private var viewModel: BotDashboardMemoryViewModel
    @State private var pendingRevokePage: BotPageSummary?

    public init(
        botName: String,
        pageSummary: BotPageSummary,
        canMutate: Bool,
        mutationDisabledReason: String?,
        viewModel: BotDashboardMemoryViewModel,
        client: (any BotDashboardMemoryClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) {
        self.botName = botName
        self.pageSummary = pageSummary
        self.canMutate = canMutate
        self.mutationDisabledReason = mutationDisabledReason
        self.viewModel = viewModel
        self.client = client
        self.onUnauthorized = onUnauthorized
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let displayPage = viewModel.selectedPageBundle?.page ?? pageSummary
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        KindTag(displayPage.sourceKindLabelKo)
                        KindTag("v\(displayPage.currentVersion)")
                        if !displayPage.compiledSha256.isEmpty {
                            KindTag("sha \(String(displayPage.compiledSha256.prefix(10)))")
                        }
                    }

                    if let pagesError = viewModel.pagesError {
                        RefusalNoticeBanner(title: "문서 상태 갱신 오류", detail: pagesError) {
                            viewModel.pagesError = nil
                        }
                    }

                    if viewModel.isLoadingPageBundle {
                        ProgressView()
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, AgentFlowSpace.u6)
                    } else if let error = viewModel.pageBundleError {
                        RefusalNoticeBanner(title: "문서를 열 수 없습니다", detail: error)
                            .accessibilityIdentifier("bot-page-viewer-refusal")
                    } else if let bundleResponse = viewModel.selectedPageBundle {
                        if let summary = bundleResponse.bundle.summary, !summary.isEmpty {
                            InlineNotice(tone: .idle, icon: "doc.text", title: "요약", detail: summary)
                        }
                        if displayPage.sourceKind == "html_subset" || bundleResponse.bundle.sourceKind == "html_subset" {
                            HtmlResultCardView(
                                title: displayPage.title,
                                rawSource: bundleResponse.bundle.rawContent ?? bundleResponse.bundle.bodyText,
                                htmlPreview: bundleResponse.htmlPreview
                            )
                            .id(displayPage.pageId)
                        } else if !bundleResponse.bundle.bodyText.isEmpty {
                            MarkdownText(
                                bundleResponse.bundle.bodyText,
                                font: AgentFlowFont.ui,
                                color: palette.fg,
                                lineSpacing: AgentFlowSpace.u1
                            )
                            .textSelection(.enabled)
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                            .accessibilityIdentifier("bot-page-viewer-body")
                        }
                        ForEach(bundleResponse.bundle.sections) { section in
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                if !section.heading.isEmpty {
                                    Text(section.heading)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                }
                                if !section.body.isEmpty {
                                    Text(section.body)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg2)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                            .padding(AgentFlowSpace.u3)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .agentFlowCard()
                        }

                        Button("문서 접근 철회") {
                            pendingRevokePage = bundleResponse.page
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                        .disabled(!canMutate || viewModel.isMutating)
                        .accessibilityIdentifier("bot-page-viewer-revoke-button")

                        if !canMutate {
                            Text(mutationDisabledReason ?? "보기 전용 연결에서는 문서를 철회할 수 없습니다.")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                        }
                    } else {
                        EmptyStateCard(title: "문서 본문이 비어 있습니다", detail: "다시 열어 최신 저장본을 확인해 주세요.")
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .modifier(BotPageWatch(
                pageId: pageSummary.pageId, viewModel: viewModel, client: client, onUnauthorized: onUnauthorized
            ))
            .navigationTitle(displayPage.title)
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { dismiss() }
                }
            }
            .alert(
                "문서 접근을 철회할까요?",
                isPresented: Binding(
                    get: { pendingRevokePage != nil },
                    set: { if !$0 { pendingRevokePage = nil } }
                ),
                presenting: pendingRevokePage
            ) { page in
                Button("접근 철회") {
                    pendingRevokePage = nil
                    Task {
                        await viewModel.revokePage(
                            pageId: page.pageId,
                            client: client,
                            onUnauthorized: onUnauthorized
                        )
                    }
                }
                Button("취소", role: .cancel) { pendingRevokePage = nil }
            } message: { page in
                Text("'\(page.title)' 문서를 철회하면 재접근이 거절됩니다.")
            }
        }
    }
}

public struct HtmlResultCardView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let title: String
    private let rawSource: String
    private let htmlPreview: BotHtmlResultPreview?
    private let externalShowRaw: Binding<Bool>?
    private let externalExpanded: Binding<Bool>?
    @State private var internalShowRaw = false
    @State private var internalExpanded = false
    @State private var inlineRawHeight: CGFloat = 160

    public init(
        title: String,
        rawSource: String,
        htmlPreview: BotHtmlResultPreview?,
        showRaw: Binding<Bool>? = nil,
        expanded: Binding<Bool>? = nil
    ) {
        self.title = title
        self.rawSource = rawSource
        self.htmlPreview = htmlPreview
        self.externalShowRaw = showRaw
        self.externalExpanded = expanded
    }

    private var showRawBinding: Binding<Bool> {
        externalShowRaw ?? $internalShowRaw
    }

    private var expandedBinding: Binding<Bool> {
        externalExpanded ?? $internalExpanded
    }

    private var showRaw: Bool {
        showRawBinding.wrappedValue
    }

    private var resolvedTitle: String {
        let trimmed = title.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? "HTML 결과" : trimmed
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        cardBody(isExpanded: false, palette: palette)
            #if os(iOS)
            .fullScreenCover(isPresented: expandedBinding) {
                NavigationStack {
                    ScrollView {
                        cardBody(isExpanded: true, palette: palette)
                            .frame(maxWidth: 960)
                            .frame(maxWidth: .infinity)
                            .padding(AgentFlowSpace.u4)
                    }
                    .screenBackground(palette)
                    .navigationTitle(resolvedTitle)
                    .navigationBarTitleDisplayMode(.inline)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("닫기") { expandedBinding.wrappedValue = false }
                                .accessibilityIdentifier("html-result-expanded-close")
                        }
                    }
                }
            }
            #else
            .sheet(isPresented: expandedBinding) {
                NavigationStack {
                    ScrollView {
                        cardBody(isExpanded: true, palette: palette)
                            .frame(maxWidth: 960)
                            .frame(maxWidth: .infinity)
                            .padding(AgentFlowSpace.u4)
                    }
                    .screenBackground(palette)
                    .navigationTitle(resolvedTitle)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) {
                            Button("닫기") { expandedBinding.wrappedValue = false }
                                .accessibilityIdentifier("html-result-expanded-close")
                        }
                    }
                }
            }
            #endif
    }

    @ViewBuilder
    private func headerControls(isExpanded: Bool, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u1) {
            Button("미리 보기") { showRawBinding.wrappedValue = false }
                .font(AgentFlowFont.xxs.weight(!showRaw ? .semibold : .regular))
                .foregroundStyle(!showRaw ? palette.fg : palette.fg3)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u1)
                .background(!showRaw ? palette.s2 : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityIdentifier(isExpanded ? "html-result-expanded-preview" : "html-result-mode-preview")
            Button("원문") { showRawBinding.wrappedValue = true }
                .font(AgentFlowFont.xxs.weight(showRaw ? .semibold : .regular))
                .foregroundStyle(showRaw ? palette.fg : palette.fg3)
                .lineLimit(1)
                .fixedSize(horizontal: true, vertical: false)
                .padding(.horizontal, AgentFlowSpace.u2)
                .padding(.vertical, AgentFlowSpace.u1)
                .background(showRaw ? palette.s2 : Color.clear)
                .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityIdentifier(isExpanded ? "html-result-expanded-raw" : "html-result-mode-raw")
            if !isExpanded {
                Button {
                    expandedBinding.wrappedValue = true
                } label: {
                    Image(systemName: "arrow.up.left.and.arrow.down.right")
                        .foregroundStyle(palette.fg3)
                }
                .frame(minWidth: 44, minHeight: 44)
                .accessibilityLabel("HTML 확대")
                .accessibilityIdentifier("html-result-expand-button")
            }
        }
    }

    @ViewBuilder
    private func cardHeader(isExpanded: Bool, palette: AgentFlowPalette) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: AgentFlowSpace.u1_5) {
                Image(systemName: "doc.text.magnifyingglass")
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
                Text(verbatim: resolvedTitle)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(minWidth: 84, maxWidth: .infinity, alignment: .leading)
                headerControls(isExpanded: isExpanded, palette: palette)
                    .fixedSize(horizontal: true, vertical: false)
            }
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                HStack(spacing: AgentFlowSpace.u1_5) {
                    Image(systemName: "doc.text.magnifyingglass")
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                    Text(verbatim: resolvedTitle)
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                HStack(spacing: 0) {
                    headerControls(isExpanded: isExpanded, palette: palette)
                    Spacer(minLength: 0)
                }
            }
        }
        .padding(.horizontal, AgentFlowSpace.u3)
        .padding(.vertical, AgentFlowSpace.u1_5)
    }

    @ViewBuilder
    private func rawTextView(palette: AgentFlowPalette) -> some View {
        if rawSource.isEmpty {
            Text("표시할 원문이 없어요.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
        } else {
            Text(verbatim: rawSource)
                .font(.system(.caption, design: .monospaced))
                .foregroundStyle(palette.fg)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(AgentFlowSpace.u3)
        }
    }

    @ViewBuilder
    private func cardBody(isExpanded: Bool, palette: AgentFlowPalette) -> some View {
        let stripped = htmlPreview?.strippedCount ?? 0
        let truncated = htmlPreview?.truncated ?? false
        let supported = (htmlPreview?.supported ?? false) && !(htmlPreview?.nodes.isEmpty ?? true)

        VStack(alignment: .leading, spacing: 0) {
            cardHeader(isExpanded: isExpanded, palette: palette)

            Divider()

            if showRaw {
                if isExpanded {
                    rawTextView(palette: palette)
                        .accessibilityIdentifier("html-result-raw-expanded")
                } else {
                    ScrollView(.vertical) {
                        rawTextView(palette: palette)
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height in
                                let clamped = min(max(height, 44), 270)
                                if abs(inlineRawHeight - clamped) > 0.5 {
                                    inlineRawHeight = clamped
                                }
                            }
                    }
                    .frame(height: min(max(inlineRawHeight, 44), 270))
                    .accessibilityIdentifier("html-result-raw")
                }
            } else {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    if stripped > 0 {
                        InlineNotice(
                            tone: .idle,
                            icon: "shield",
                            title: "보안 안내",
                            detail: "보안상 허용되지 않은 요소 \(stripped)개를 표시에서 제외했어요."
                        )
                        .accessibilityIdentifier("html-result-stripped-notice")
                    }
                    if truncated {
                        InlineNotice(
                            tone: .idle,
                            icon: "scissors",
                            title: "일부 표시",
                            detail: "일부만 표시해요. 전체는 원문에서 확인하세요."
                        )
                        .accessibilityIdentifier("html-result-truncated-notice")
                    }
                    if supported, let nodes = htmlPreview?.nodes {
                        ForEach(Array(nodes.enumerated()), id: \.offset) { _, node in
                            nodeView(node, isExpanded: isExpanded, palette: palette)
                        }
                    } else {
                        InlineNotice(
                            tone: .needs,
                            icon: "exclamationmark.triangle",
                            title: "지원하지 않는 HTML 결과입니다",
                            detail: unsupportedDetail(htmlPreview?.unsupportedReason)
                        )
                        .accessibilityIdentifier("html-result-unsupported")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier(isExpanded ? "html-result-preview-expanded" : "html-result-preview")
            }
        }
        .agentFlowCard()
        .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.xl, style: .continuous))
        .accessibilityIdentifier(isExpanded ? "html-result-card-expanded" : "html-result-card")
    }

    @ViewBuilder
    private func nodeView(_ node: BotHtmlPreviewNode, isExpanded: Bool, palette: AgentFlowPalette) -> some View {
        switch node {
        case .heading(let level, let text):
            Text(verbatim: text)
                .font(level <= 2 ? AgentFlowFont.title.weight(.semibold) : AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .paragraph(let text):
            Text(verbatim: text)
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        case .quote(let text):
            HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                Rectangle()
                    .fill(palette.line)
                    .frame(width: 2)
                Text(verbatim: text)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .fixedSize(horizontal: false, vertical: true)
        case .code(let text):
            ScrollView(.horizontal) {
                Text(verbatim: text)
                    .font(.system(.caption, design: .monospaced))
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: true, vertical: true)
                    .padding(AgentFlowSpace.u2_5)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(palette.s2)
            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.sm))
        case .list(let ordered, let items):
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                ForEach(Array(items.enumerated()), id: \.offset) { idx, item in
                    Text(verbatim: "\(ordered ? "\(idx + 1)." : "•") \(item)")
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        case .table(let caption, let headers, let rows):
            let numericColumns = NaraInlineReportTableLayout.numericColumnFlags(headers: headers, rows: rows)
            let columnWidths = NaraInlineReportTableLayout.columnWidths(
                headers: headers,
                rows: rows,
                numericColumns: numericColumns,
                minWidth: 88,
                maxWidth: isExpanded ? 280 : 220,
                horizontalPadding: AgentFlowSpace.u5
            )
            let columnCount = columnWidths.count
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                if let caption, !caption.isEmpty {
                    Text(verbatim: caption)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if columnCount > 0 {
                    ScrollView(.horizontal) {
                        VStack(alignment: .leading, spacing: 0) {
                            if !headers.isEmpty {
                                HStack(alignment: .top, spacing: 0) {
                                    ForEach(0..<columnCount, id: \.self) { colIdx in
                                        let header = colIdx < headers.count ? headers[colIdx] : ""
                                        Text(verbatim: header)
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.fg3)
                                            .fixedSize(horizontal: false, vertical: true)
                                            .padding(.horizontal, AgentFlowSpace.u2_5)
                                            .padding(.vertical, AgentFlowSpace.u2)
                                            .frame(width: columnWidths[colIdx], alignment: .leading)
                                    }
                                }
                                .background(palette.s2)
                                Divider()
                            }
                            ForEach(Array(rows.enumerated()), id: \.offset) { rowIdx, row in
                                HStack(alignment: .top, spacing: 0) {
                                    ForEach(0..<columnCount, id: \.self) { colIdx in
                                        let cell = colIdx < row.count ? row[colIdx] : ""
                                        Text(verbatim: cell)
                                            .font(colIdx == 0 && !headers.isEmpty ? AgentFlowFont.ui.weight(.medium) : AgentFlowFont.ui)
                                            .foregroundStyle(colIdx == 0 && !headers.isEmpty ? palette.fg : palette.fg2)
                                            .fixedSize(horizontal: false, vertical: true)
                                            .padding(.horizontal, AgentFlowSpace.u2_5)
                                            .padding(.vertical, AgentFlowSpace.u2)
                                            .frame(width: columnWidths[colIdx], alignment: .leading)
                                    }
                                }
                                if rowIdx < rows.count - 1 {
                                    Divider()
                                }
                            }
                        }
                    }
                    .overlay(
                        RoundedRectangle(cornerRadius: AgentFlowRadius.sm)
                            .stroke(palette.line, lineWidth: 1)
                    )
                    .accessibilityIdentifier("html-result-table-scroll")
                }
            }
        case .divider:
            Divider()
        }
    }

    private func unsupportedDetail(_ reason: String?) -> String {
        switch reason {
        case "html_too_large":
            return "파일 크기가 커서 안전한 미리 보기를 만들지 못했습니다. 원문에서 텍스트로 확인해 주세요."
        case "no_renderable_content":
            return "실행 요소나 지원되지 않는 태그를 제외하고 표시할 읽기 전용 내용이 없습니다."
        default:
            return "서버가 허용한 읽기 전용 구조가 없어 미리 보기를 표시할 수 없습니다. 원문만 볼 수 있습니다."
        }
    }
}
