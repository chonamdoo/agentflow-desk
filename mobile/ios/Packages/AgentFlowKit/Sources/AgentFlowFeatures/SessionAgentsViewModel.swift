import AgentFlowData
import AgentFlowDomain
import Foundation
import Observation

@MainActor
@Observable
public final class SessionAgentsViewModel {
    public private(set) var selectedScope: SessionAgentsScope = .active
    public private(set) var page: SessionAgentsPage?
    public private(set) var items: [SessionAgentItem] = []
    public private(set) var isLoading = false
    public private(set) var isLoadingMore = false
    public private(set) var errorMessage: String?
    public private(set) var staleReloadNotice: String?
    public private(set) var isCapabilityUnavailable = false
    public private(set) var isUnauthorized = false
    public private(set) var lastRevision: String?

    private var activeSessionId: String?
    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var loadGeneration: UInt64 = 0
    private var appliedGeneration: UInt64 = 0

    public init() {}

    public var matchingPage: SessionAgentsPage? {
        guard let page, page.scope == selectedScope else {
            return nil
        }
        return page
    }

    public var currentNextCursor: String? {
        matchingPage?.nextCursor
    }

    public var isUnqueriedForCurrentScope: Bool {
        !isLoading && matchingPage == nil && items.isEmpty && errorMessage == nil
    }

    public func canDisplay(supportsSessionAgents: Bool) -> Bool {
        supportsSessionAgents && !isCapabilityUnavailable
    }

    public func reset(
        sessionId: String?,
        hostId: String?,
        authContextKey: String? = nil
    ) {
        loadGeneration &+= 1
        appliedGeneration = loadGeneration
        activeSessionId = sessionId
        activeHostId = hostId
        activeAuthContextKey = authContextKey
        selectedScope = .active
        page = nil
        items = []
        isLoading = false
        isLoadingMore = false
        errorMessage = nil
        staleReloadNotice = nil
        isCapabilityUnavailable = false
        isUnauthorized = false
        lastRevision = nil
    }

    public func syncCapability(available: Bool) {
        if available {
            guard isCapabilityUnavailable else { return }
            isCapabilityUnavailable = false
            errorMessage = nil
            return
        }
        loadGeneration &+= 1
        appliedGeneration = loadGeneration
        page = nil
        items = []
        isLoading = false
        isLoadingMore = false
        errorMessage = nil
        staleReloadNotice = nil
        lastRevision = nil
    }

    public func markOffline() {
        loadGeneration &+= 1
        isLoading = false
        isLoadingMore = false
    }

    public func trailingSummaryKo(
        supportsSessionAgents: Bool,
        isOffline: Bool = false
    ) -> String {
        guard supportsSessionAgents, !isCapabilityUnavailable else {
            return "확인할 수 없음"
        }
        if isUnauthorized || errorMessage != nil {
            return "확인할 수 없음"
        }
        if let page {
            let loadedCount = page.scope == selectedScope ? items.count : page.items.count
            return page.trailingSummaryKo(loadedItemsCount: loadedCount)
        }
        if isLoading && !isOffline {
            return "확인 중…"
        }
        return "확인할 수 없음"
    }

    public func hasFailedAgents(supportsSessionAgents: Bool) -> Bool {
        guard supportsSessionAgents, !isCapabilityUnavailable else {
            return false
        }
        if isUnauthorized || errorMessage != nil {
            return true
        }
        if let counts = page?.counts {
            return counts.failed > 0
        }
        if let taskCounts = page?.taskCounts {
            return taskCounts.failed > 0
        }
        return items.contains(where: \.isFailed)
    }

    public func loadInitial(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        scope: SessionAgentsScope? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        repository: (any SessionAgentsRepository)?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        if activeSessionId != sessionId
            || activeHostId != hostId
            || activeAuthContextKey != authContextKey {
            reset(sessionId: sessionId, hostId: hostId, authContextKey: authContextKey)
        }
        let targetScope = scope ?? selectedScope
        selectedScope = targetScope
        guard isAvailableNow() else {
            syncCapability(available: false)
            return
        }
        guard !isCapabilityUnavailable, !isUnauthorized else {
            isLoading = false
            isLoadingMore = false
            return
        }
        guard !isOffline, let repository, let hostId, !hostId.isEmpty else {
            isLoading = false
            isLoadingMore = false
            return
        }
        await performLoad(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            scope: targetScope,
            append: false,
            cursor: nil,
            retriedStale: false,
            staleNotice: nil,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: repository,
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    public func selectScope(
        _ scope: SessionAgentsScope,
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        repository: (any SessionAgentsRepository)?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        if activeSessionId != sessionId
            || activeHostId != hostId
            || activeAuthContextKey != authContextKey {
            reset(sessionId: sessionId, hostId: hostId, authContextKey: authContextKey)
        }
        if selectedScope == scope && matchingPage != nil && !isLoading && errorMessage == nil {
            return
        }
        loadGeneration &+= 1
        appliedGeneration = loadGeneration
        selectedScope = scope
        page = nil
        items = []
        isLoading = false
        isLoadingMore = false
        errorMessage = nil
        staleReloadNotice = nil
        guard isAvailableNow() else {
            syncCapability(available: false)
            return
        }
        guard !isCapabilityUnavailable, !isUnauthorized, !isOffline, let repository, let hostId, !hostId.isEmpty else {
            return
        }
        await performLoad(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            scope: scope,
            append: false,
            cursor: nil,
            retriedStale: false,
            staleNotice: nil,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: repository,
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    public func loadMore(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        repository: (any SessionAgentsRepository)?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        guard isAvailableNow() else {
            syncCapability(available: false)
            return
        }
        guard !isCapabilityUnavailable,
              !isUnauthorized,
              !isOffline,
              let repository,
              let hostId,
              !hostId.isEmpty,
              activeSessionId == sessionId,
              activeHostId == hostId,
              activeAuthContextKey == authContextKey,
              !isLoading,
              !isLoadingMore,
              let currentPage = matchingPage,
              let cursor = currentPage.nextCursor,
              !cursor.isEmpty else {
            return
        }
        await performLoad(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            scope: selectedScope,
            append: true,
            cursor: cursor,
            retriedStale: false,
            staleNotice: nil,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: repository,
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    public func handleRealtimeEvent(
        _ event: SessionAgentsStreamEvent,
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        repository: (any SessionAgentsRepository)?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        guard isAvailableNow() else {
            syncCapability(available: false)
            return
        }
        guard !isCapabilityUnavailable, !isUnauthorized else {
            return
        }
        switch event {
        case .updated(let payload):
            guard payload.matches(sessionId: sessionId), !isOffline else { return }
            let alreadyCurrent = !payload.revision.isEmpty
                && lastRevision == payload.revision
                && matchingPage?.revision == payload.revision
                && errorMessage == nil
                && !isLoading
                && !isLoadingMore
            if alreadyCurrent {
                return
            }
            await loadInitial(
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: authContextKey,
                scope: selectedScope,
                isAvailableNow: isAvailableNow,
                isOffline: isOffline,
                repository: repository,
                onUnauthorized: onUnauthorized,
                onCapabilityUnavailable: onCapabilityUnavailable
            )
        case .resync:
            guard !isOffline else { return }
            await loadInitial(
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: authContextKey,
                scope: selectedScope,
                isAvailableNow: isAvailableNow,
                isOffline: isOffline,
                repository: repository,
                onUnauthorized: onUnauthorized,
                onCapabilityUnavailable: onCapabilityUnavailable
            )
        case .disconnected:
            markOffline()
        }
    }

    package func loadInitial(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        scope: SessionAgentsScope? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        workspace: WorkspaceClient?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        await loadInitial(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            scope: scope,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: workspace?.sessionAgentsRepository(),
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    package func selectScope(
        _ scope: SessionAgentsScope,
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        workspace: WorkspaceClient?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        await selectScope(
            scope,
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: workspace?.sessionAgentsRepository(),
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    package func loadMore(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        workspace: WorkspaceClient?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        await loadMore(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: workspace?.sessionAgentsRepository(),
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    package func handleRealtimeEvent(
        _ event: SessionAgentsStreamEvent,
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool = false,
        workspace: WorkspaceClient?,
        onUnauthorized: (@MainActor () -> Void)? = nil,
        onCapabilityUnavailable: (@MainActor () -> Void)? = nil
    ) async {
        await handleRealtimeEvent(
            event,
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            isAvailableNow: isAvailableNow,
            isOffline: isOffline,
            repository: workspace?.sessionAgentsRepository(),
            onUnauthorized: onUnauthorized,
            onCapabilityUnavailable: onCapabilityUnavailable
        )
    }

    private func performLoad(
        sessionId: String,
        hostId: String,
        authContextKey: String?,
        scope: SessionAgentsScope,
        append: Bool,
        cursor: String?,
        retriedStale: Bool,
        staleNotice: String?,
        isAvailableNow: @MainActor () -> Bool,
        isOffline: Bool,
        repository: any SessionAgentsRepository,
        onUnauthorized: (@MainActor () -> Void)?,
        onCapabilityUnavailable: (@MainActor () -> Void)?
    ) async {
        guard isAvailableNow(), !isCapabilityUnavailable, !isUnauthorized, !isOffline else {
            if !isAvailableNow() {
                syncCapability(available: false)
            }
            return
        }
        loadGeneration &+= 1
        let reqGen = loadGeneration
        let expectedRevision = append ? matchingPage?.revision : nil
        isLoading = !append
        isLoadingMore = append
        errorMessage = nil
        if let staleNotice {
            staleReloadNotice = staleNotice
        } else if !append {
            staleReloadNotice = nil
        }

        do {
            let fetched = try await repository.fetchSessionAgents(
                sessionId: sessionId,
                scope: scope,
                limit: SessionAgentsContract.defaultLimit,
                cursor: append ? cursor : nil
            )
            guard !Task.isCancelled,
                  loadGeneration == reqGen,
                  reqGen >= appliedGeneration,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == authContextKey,
                  selectedScope == scope,
                  !isCapabilityUnavailable,
                  !isUnauthorized else {
                return
            }
            guard isAvailableNow() else {
                syncCapability(available: false)
                return
            }
            guard fetched.sessionId == sessionId, fetched.scope == scope else {
                isLoading = false
                isLoadingMore = false
                return
            }
            if append,
               let expectedRevision,
               !expectedRevision.isEmpty,
               !fetched.revision.isEmpty,
               fetched.revision != expectedRevision,
               !retriedStale {
                await performLoad(
                    sessionId: sessionId,
                    hostId: hostId,
                    authContextKey: authContextKey,
                    scope: scope,
                    append: false,
                    cursor: nil,
                    retriedStale: true,
                    staleNotice: "목록이 바뀌어 처음부터 다시 불러왔어요.",
                    isAvailableNow: isAvailableNow,
                    isOffline: isOffline,
                    repository: repository,
                    onUnauthorized: onUnauthorized,
                    onCapabilityUnavailable: onCapabilityUnavailable
                )
                return
            }
            appliedGeneration = reqGen
            lastRevision = fetched.revision
            page = fetched
            errorMessage = nil
            staleReloadNotice = staleNotice
            if append {
                let existingKeys = Set(items.map(\.key))
                let appended = fetched.items.filter { !existingKeys.contains($0.key) }
                items.append(contentsOf: appended)
            } else {
                items = fetched.items
            }
            isLoading = false
            isLoadingMore = false
        } catch {
            guard !Task.isCancelled,
                  loadGeneration == reqGen,
                  reqGen >= appliedGeneration,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == authContextKey else {
                return
            }
            if Self.isUnauthorizedError(error) {
                loadGeneration &+= 1
                appliedGeneration = loadGeneration
                isUnauthorized = true
                page = nil
                items = []
                lastRevision = nil
                staleReloadNotice = nil
                isLoading = false
                isLoadingMore = false
                errorMessage = "기기 인증이 만료됐어요. 다시 연결한 뒤 확인해 주세요."
                onUnauthorized?()
                return
            }
            if Self.isCapabilityUnavailableError(error) {
                loadGeneration &+= 1
                appliedGeneration = loadGeneration
                isCapabilityUnavailable = true
                page = nil
                items = []
                lastRevision = nil
                staleReloadNotice = nil
                isLoading = false
                isLoadingMore = false
                errorMessage = "이 서버에서는 대화 에이전트 목록을 지원하지 않아요."
                onCapabilityUnavailable?()
                return
            }
            guard selectedScope == scope else {
                isLoading = false
                isLoadingMore = false
                return
            }
            guard isAvailableNow() else {
                syncCapability(available: false)
                return
            }
            isLoading = false
            isLoadingMore = false
            if case let DomainError.serverRefused(rawCode, _) = error {
                let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                if code == "agents_cursor_stale" && append && !retriedStale {
                    page = page?.clearingNextCursor()
                    await performLoad(
                        sessionId: sessionId,
                        hostId: hostId,
                        authContextKey: authContextKey,
                        scope: scope,
                        append: false,
                        cursor: nil,
                        retriedStale: true,
                        staleNotice: "목록이 바뀌어 처음부터 다시 불러왔어요.",
                        isAvailableNow: isAvailableNow,
                        isOffline: isOffline,
                        repository: repository,
                        onUnauthorized: onUnauthorized,
                        onCapabilityUnavailable: onCapabilityUnavailable
                    )
                    return
                }
                if code == "invalid_cursor" {
                    page = page?.clearingNextCursor()
                    errorMessage = "이전 페이지 위치가 만료되었어요. 처음부터 다시 불러와 주세요."
                    return
                }
            }
            errorMessage = Self.errorMessageKo(error)
        }
    }

    private static func isUnauthorizedError(_ error: Error) -> Bool {
        if case DomainError.unauthorized = error {
            return true
        }
        if case let DomainError.serverRefused(rawCode, _) = error {
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            return code == "unauthorized" || code == "sign_in_required" || code == "token_revoked"
        }
        return false
    }

    private static func isCapabilityUnavailableError(_ error: Error) -> Bool {
        if case let DomainError.serverRefused(rawCode, _) = error {
            return rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "capability_unavailable"
        }
        return false
    }

    public static func errorMessageKo(_ error: Error) -> String {
        if isUnauthorizedError(error) {
            return "기기 인증이 만료됐어요. 다시 연결한 뒤 확인해 주세요."
        }
        guard case let DomainError.serverRefused(rawCode, message) = error else {
            return UserFacingCopy.errorMessageKo(error)
        }
        let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        switch code {
        case "agents_cursor_stale":
            return "에이전트 목록이 바뀌어 처음부터 다시 불러와 주세요."
        case "invalid_cursor":
            return "이전 페이지 위치가 만료되었어요. 처음부터 다시 불러와 주세요."
        case "capability_unavailable":
            return "이 서버에서는 대화 에이전트 목록을 지원하지 않아요."
        case "session_not_found":
            return "대화 에이전트 목록을 찾을 수 없어요."
        default:
            return UserFacingCopy.refusalMessageKo(code: code, fallback: message)
        }
    }
}
