import AgentFlowDomain
import Foundation
import Observation

public enum PmWorkTaskFilter: String, CaseIterable, Sendable, Equatable {
    case all
    case needsReview
    case running
    case missing

    public func matches(
        _ task: PmWorkTask,
        verification: PmWorkTaskResultVerification = .present
    ) -> Bool {
        switch self {
        case .all:
            return true
        case .needsReview:
            switch task.status {
            case .needsReview, .unknown:
                return true
            default:
                return false
            }
        case .running:
            return task.status == .running
        case .missing:
            return task.resultBucket(verification: verification) == .missing
        }
    }
}

@MainActor
public final class PmWorkTasksAnswerSeenStore {
    public static let shared = PmWorkTasksAnswerSeenStore()
    private var countsByKey: [String: Int] = [:]

    public init() {}

    public func key(hostId: String?, authContextKey: String?, pmSessionId: String) -> String {
        "\(hostId ?? "local")|\(authContextKey ?? "offline")|\(pmSessionId)"
    }

    public func recordSeen(hostId: String?, authContextKey: String?, pmSessionId: String, answerCount: Int) {
        let storageKey = key(hostId: hostId, authContextKey: authContextKey, pmSessionId: pmSessionId)
        countsByKey[storageKey] = max(0, answerCount)
    }

    public func unreadCount(hostId: String?, authContextKey: String?, pmSessionId: String, currentAnswerCount: Int) -> Int {
        let storageKey = key(hostId: hostId, authContextKey: authContextKey, pmSessionId: pmSessionId)
        guard let seen = countsByKey[storageKey] else {
            return 0
        }
        return max(0, currentAnswerCount - seen)
    }

    public func reset() {
        countsByKey.removeAll()
    }
}

public enum PmWorkTasksCopy {
    public static func statusTone(_ status: PmWorkTaskStatus) -> StatusTone {
        switch status {
        case .needsReview, .unknown:
            return .needs
        case .running:
            return .running
        case .done:
            return .done
        case .failed:
            return .failed
        case .notStarted, .waiting, .paused:
            return .idle
        }
    }

    public static func elapsedText(_ elapsedMs: Int64?) -> String? {
        guard let elapsedMs, elapsedMs >= 0 else { return nil }
        let totalSeconds = elapsedMs / 1_000
        if totalSeconds < 60 {
            return "\(totalSeconds)초"
        }
        let totalMinutes = totalSeconds / 60
        if totalMinutes < 60 {
            return "\(totalMinutes)분"
        }
        let hours = totalMinutes / 60
        let minutes = totalMinutes % 60
        return minutes == 0 ? "\(hours)시간" : "\(hours)시간 \(minutes)분"
    }

    public static func errorMessageKo(_ error: Error) -> String {
        guard case let DomainError.serverRefused(code, message) = error else {
            return UserFacingCopy.errorMessageKo(error)
        }
        switch code {
        case "mobile_readonly", "readonly_forbidden", "forbidden", "mobile_scope_denied", "mobile_forbidden":
            return "보기 전용 연결에서는 작업을 바꿀 수 없어요."
        case "owner_required":
            return "소유자 계정에서만 처리할 수 있어요."
        case "estop_active", "estop_epoch_changed":
            return "전체 정지가 걸려 있어 진행할 수 없어요."
        case "host_boot_hold", "boot_hold_active":
            return "컴퓨터가 재개 대기 상태라 지금은 이어 할 수 없어요."
        case "task_already_done":
            return "이미 완료된 작업이에요."
        case "work_task_not_running":
            return "지금 실행 중인 작업이 아니에요."
        case "work_task_not_resumable":
            return "지금 상태에서는 이어 갈 수 없어요."
        case "work_session_archived":
            return "보관된 담당 대화예요. 보관을 푼 뒤 이어 가세요."
        case "project_archived":
            return "제거된 프로젝트라 이어 갈 수 없어요."
        case "provider_mcp_unsupported":
            return "이 공급자는 작업 결과 제출 도구를 지원하지 않아요."
        case "request_already_settled":
            return "이미 답했거나 닫힌 요청이에요."
        case "capability_unavailable":
            return "이 서버에서는 작업 세션 기능이 꺼져 있어요."
        case "session_not_found", "work_tasks_not_found", "work_task_not_found":
            return "이 프로젝트의 작업 목록을 찾을 수 없어요."
        default:
            return UserFacingCopy.refusalMessageKo(code: code, fallback: message)
        }
    }
}

public enum PmWorkTasksLoadFailure: Sendable, Equatable {
    case offline
    case scopeChanged
    case failed
}

@MainActor
@Observable
public final class PmWorkTasksViewModel {
    public private(set) var view: PmWorkTasksView?
    public private(set) var selectedDetail: PmWorkTaskDetail?
    public var filter: PmWorkTaskFilter = .all
    public private(set) var isLoading = false
    public private(set) var isLoadingDetail = false
    public private(set) var busyTaskId: String?
    public private(set) var busyRequestId: String?
    public private(set) var loadError: String?
    public private(set) var loadErrorCode: String?
    public private(set) var loadFailureKind: PmWorkTasksLoadFailure?
    public private(set) var detailError: String?
    public private(set) var actionError: String?
    public private(set) var actionNotice: String?
    public private(set) var isContinuingPmTeam = false
    public private(set) var pmTeamContinueError: String?
    public private(set) var resultVerificationByScopeKey: [String: PmWorkTaskResultVerification] = [:]
    public private(set) var skillEvidenceByScopeKey: [String: PmWorkTaskSkillEvidence] = [:]
    public private(set) var skillEvidenceFailedScopeKeys: Set<String> = []
    public private(set) var connectionStale = false
    public private(set) var detailRefreshPendingAfterReconnect = false
    public private(set) var isFeatureDisabled = false
    public private(set) var hasResolvedInitialLoad = false
    public private(set) var isMismatchedOwner = false
    public private(set) var isScopeDenied = false
    public private(set) var isPastAttempt = false
    public private(set) var isUnlinkedWorkSession = false

    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var activeProjectId: String?
    private var activePmSessionId: String?
    private var activeCurrentSessionId: String?
    private var activeIsWorkTaskSession = false
    private var inspectedTaskId: String?
    private var loadGeneration: UInt64 = 0
    private var detailGeneration: UInt64 = 0
    private var needsDetailConfirmation = false
    private var resultVerifyTask: Task<Void, Never>?
    private let seenStore: PmWorkTasksAnswerSeenStore

    public init(seenStore: PmWorkTasksAnswerSeenStore = .shared) {
        self.seenStore = seenStore
    }

    public var lastRevision: String? {
        view?.revision
    }

    public var tasks: [PmWorkTask] {
        view?.tasks ?? []
    }

    public func taskResultVerification(for task: PmWorkTask) -> PmWorkTaskResultVerification {
        guard task.requiresDetailResultVerification else {
            return .present
        }
        if loadError != nil || isScopeDenied {
            return .failed
        }
        if connectionStale || detailRefreshPendingAfterReconnect {
            return .pending
        }
        if let cached = resultVerificationByScopeKey[task.scopeKey] {
            return cached
        }
        if let detail = selectedDetail, detail.task.scopeKey == task.scopeKey {
            return PmWorkTaskResultVerification.resolve(task: task, detail: detail)
        }
        return .pending
    }

    public func taskSkillEvidence(for task: PmWorkTask) -> PmWorkTaskSkillEvidence? {
        guard !connectionStale,
              !detailRefreshPendingAfterReconnect,
              loadError == nil,
              !isScopeDenied,
              !isMismatchedOwner,
              !skillEvidenceFailedScopeKeys.contains(task.scopeKey) else {
            return nil
        }
        if detailError != nil && (inspectedTaskId == task.id || selectedDetail?.task.scopeKey == task.scopeKey) {
            return nil
        }
        let matchingSelectedDetail = (detailError == nil && selectedDetail?.task.scopeKey == task.scopeKey)
            ? selectedDetail
            : nil
        let raw = skillEvidenceByScopeKey[task.scopeKey]
            ?? matchingSelectedDetail?.task.skillEvidence
            ?? task.skillEvidence
        return PmWorkTaskSkillEvidence.scoped(
            raw,
            expectedAttempt: task.attempt ?? 1,
            expectedSessionId: task.sessionId,
            completion: task.completion,
            scopeMatches: true,
            connectionStale: false
        )
    }

    public func isTaskResultMissing(_ task: PmWorkTask) -> Bool {
        taskResultVerification(for: task) == .missing
    }

    public var filteredTasks: [PmWorkTask] {
        tasks.filter { filter.matches($0, verification: taskResultVerification(for: $0)) }
    }

    public var resultsSummary: PmWorkTasksResultsSummary {
        PmWorkTasksResultPlanner.summarize(tasks, verification: taskResultVerification(for:))
    }

    public var needsReviewCount: Int {
        tasks.filter { PmWorkTaskFilter.needsReview.matches($0) }.count
    }

    public var runningCount: Int {
        tasks.filter { $0.status == .running }.count
    }

    public var doneCount: Int {
        resultsSummary.succeeded
    }

    public var failedCount: Int {
        resultsSummary.failed
    }

    public var pausedCount: Int {
        resultsSummary.deferred
    }

    public var missingCount: Int {
        resultsSummary.missing
    }

    public var hasPmTeamSummary: Bool {
        view?.pm?.hasTeamInfo == true
    }

    public var shouldShowTaskList: Bool {
        !isFeatureDisabled && !isMismatchedOwner && !isScopeDenied && (!tasks.isEmpty || hasPmTeamSummary)
    }

    public var shouldShowEmptyListError: Bool {
        !isFeatureDisabled && !isMismatchedOwner && !isScopeDenied && tasks.isEmpty && loadError != nil
    }

    public var shouldShowScopeDeniedNotice: Bool {
        isScopeDenied && !isFeatureDisabled && !isMismatchedOwner && loadError != nil
    }

    public var canRetryLoad: Bool {
        loadFailureKind == .failed || loadFailureKind == .offline
    }

    public var isWorkSessionWriteLocked: Bool {
        if isPastAttempt {
            return true
        }
        guard activeIsWorkTaskSession else {
            return false
        }
        if isMismatchedOwner || isScopeDenied || isUnlinkedWorkSession || isFeatureDisabled {
            return true
        }
        if loadError != nil || detailError != nil || needsDetailConfirmation {
            return true
        }
        return activeTaskDetail == nil
    }

    public func matchesActiveWorkTaskSession(_ sessionId: String) -> Bool {
        activeIsWorkTaskSession && activeCurrentSessionId == sessionId
    }

    public var activeTask: PmWorkTask? {
        guard activeIsWorkTaskSession, let currentId = activeCurrentSessionId else {
            return nil
        }
        return tasks.first { $0.sessionId == currentId }
    }

    public var activeTaskDetail: PmWorkTaskDetail? {
        guard let detail = selectedDetail, let task = activeTask,
              detail.task.id == task.id, detail.task.sessionId == task.sessionId else {
            return nil
        }
        return detail
    }

    public var unreadPmAnswerCount: Int {
        guard activeIsWorkTaskSession,
              !isMismatchedOwner,
              let pmId = activePmSessionId,
              let answerCount = view?.pm?.answerCount else {
            return 0
        }
        return seenStore.unreadCount(
            hostId: activeHostId,
            authContextKey: activeAuthContextKey,
            pmSessionId: pmId,
            currentAnswerCount: answerCount
        )
    }

    public static func shouldLoad(
        capabilities: PhaseBServerCapabilities?,
        isPmSession: Bool,
        isWorkTaskWithParent: Bool,
        initialWorkTasks: PmWorkTasksView?
    ) -> Bool {
        guard isPmSession || isWorkTaskWithParent else { return false }
        if case .unavailable(let reason) = capabilities?.sessionsPmWorkTasks,
           reason?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty == false {
            return false
        }
        if capabilities?.supportsPmWorkTasks == true {
            return true
        }
        return initialWorkTasks != nil
    }

    public static func canMutate(
        scope: MobileScope?,
        estopActive: Bool,
        hostMode: HostMode?,
        isOffline: Bool,
        isArchived: Bool,
        isPastAttempt: Bool,
        isAccessUnavailable: Bool,
        isMismatchedOwner: Bool,
        isUnlinkedWorkSession: Bool = false,
        isScopeDenied: Bool = false
    ) -> Bool {
        guard scope == .standard,
              !estopActive,
              !isOffline,
              !isArchived,
              !isPastAttempt,
              !isAccessUnavailable,
              !isMismatchedOwner,
              !isUnlinkedWorkSession,
              !isScopeDenied else {
            return false
        }
        return hostMode != .quarantine && hostMode != .adopting
    }

    public func resetContext() {
        loadGeneration &+= 1
        detailGeneration &+= 1
        resultVerifyTask?.cancel()
        resultVerifyTask = nil
        needsDetailConfirmation = false
        view = nil
        selectedDetail = nil
        filter = .all
        isLoading = false
        isLoadingDetail = false
        busyTaskId = nil
        busyRequestId = nil
        loadError = nil
        loadErrorCode = nil
        loadFailureKind = nil
        detailError = nil
        actionError = nil
        actionNotice = nil
        isContinuingPmTeam = false
        pmTeamContinueError = nil
        resultVerificationByScopeKey = [:]
        skillEvidenceByScopeKey = [:]
        skillEvidenceFailedScopeKeys = []
        connectionStale = false
        detailRefreshPendingAfterReconnect = false
        isFeatureDisabled = false
        hasResolvedInitialLoad = false
        isMismatchedOwner = false
        isScopeDenied = false
        isPastAttempt = false
        isUnlinkedWorkSession = false
        activeHostId = nil
        activeAuthContextKey = nil
        activeProjectId = nil
        activePmSessionId = nil
        activeCurrentSessionId = nil
        activeIsWorkTaskSession = false
        inspectedTaskId = nil
    }

    public func setInspectedTaskId(_ taskId: String?) {
        inspectedTaskId = taskId
    }

    public func markConnectionStale() {
        guard activePmSessionId != nil else { return }
        connectionStale = true
        if activeIsWorkTaskSession || selectedDetail != nil || inspectedTaskId != nil {
            detailRefreshPendingAfterReconnect = true
        }
    }

    public func forceRefreshAfterReconnect(
        expectedProjectId: String?,
        repository: (any PmWorkTasksRepository)?,
        allowLoad: Bool
    ) async {
        guard let pmSessionId = activePmSessionId,
              let currentSessionId = activeCurrentSessionId else {
            return
        }
        resultVerifyTask?.cancel()
        resultVerifyTask = nil
        resultVerificationByScopeKey = [:]
        skillEvidenceByScopeKey = [:]
        skillEvidenceFailedScopeKeys = []
        connectionStale = true
        if activeIsWorkTaskSession || selectedDetail != nil || inspectedTaskId != nil {
            detailRefreshPendingAfterReconnect = true
        }
        await load(
            hostId: activeHostId,
            authContextKey: activeAuthContextKey,
            expectedProjectId: expectedProjectId ?? activeProjectId,
            pmSessionId: pmSessionId,
            currentSessionId: currentSessionId,
            isWorkTaskSession: activeIsWorkTaskSession,
            repository: repository,
            allowLoad: allowLoad,
            isKnownPastAttempt: isPastAttempt,
            forceReloadDetail: true
        )
    }

    public func seedInitialSnapshot(
        _ snapshot: PmWorkTasksView?,
        hostId: String?,
        authContextKey: String?,
        expectedProjectId: String?,
        pmSessionId: String,
        currentSessionId: String,
        isWorkTaskSession: Bool
    ) {
        guard let snapshot else { return }
        if snapshot.sessionId != pmSessionId {
            return
        }
        if let expectedProjectId, !expectedProjectId.isEmpty, snapshot.projectId != expectedProjectId {
            return
        }
        let resolvedAuth = authContextKey ?? "offline"
        if activeHostId != hostId
            || activeAuthContextKey != resolvedAuth
            || activePmSessionId != pmSessionId
            || activeCurrentSessionId != currentSessionId {
            resetContext()
            activeHostId = hostId
            activeAuthContextKey = resolvedAuth
            activeProjectId = expectedProjectId
            activePmSessionId = pmSessionId
            activeCurrentSessionId = currentSessionId
            activeIsWorkTaskSession = isWorkTaskSession
        }
        view = snapshot
        if !isWorkTaskSession, let count = snapshot.pm?.answerCount {
            seenStore.recordSeen(
                hostId: hostId,
                authContextKey: resolvedAuth,
                pmSessionId: pmSessionId,
                answerCount: count
            )
        }
    }

    public func clearActionFeedback() {
        actionError = nil
        actionNotice = nil
        pmTeamContinueError = nil
    }

    public func load(
        hostId: String?,
        authContextKey: String?,
        expectedProjectId: String?,
        pmSessionId: String,
        currentSessionId: String,
        isWorkTaskSession: Bool,
        repository: (any PmWorkTasksRepository)?,
        allowLoad: Bool,
        isKnownPastAttempt: Bool = false,
        isOffline: Bool = false,
        isFeatureDisabled: Bool = false,
        forceReloadDetail: Bool = false
    ) async {
        let resolvedAuth = authContextKey ?? "offline"
        let switched = activeHostId != hostId
            || activeAuthContextKey != resolvedAuth
            || activeProjectId != expectedProjectId
            || activePmSessionId != pmSessionId
            || activeCurrentSessionId != currentSessionId
            || activeIsWorkTaskSession != isWorkTaskSession

        if switched {
            let preservePreview = activePmSessionId == pmSessionId
                && activeHostId == hostId
                && inspectedTaskId != nil
            let preservedTaskId = preservePreview ? inspectedTaskId : nil
            let preservedDetail = preservePreview ? selectedDetail : nil
            let preservedDetailError = preservePreview ? detailError : nil
            resetContext()
            activeHostId = hostId
            activeAuthContextKey = resolvedAuth
            activeProjectId = expectedProjectId
            activePmSessionId = pmSessionId
            activeCurrentSessionId = currentSessionId
            activeIsWorkTaskSession = isWorkTaskSession
            if let preservedTaskId {
                inspectedTaskId = preservedTaskId
                selectedDetail = preservedDetail
                detailError = preservedDetailError
            }
        }

        if isKnownPastAttempt {
            isPastAttempt = true
        }

        if isFeatureDisabled {
            resultVerifyTask?.cancel()
            resultVerifyTask = nil
            view = nil
            selectedDetail = nil
            loadError = nil
            loadErrorCode = nil
            loadFailureKind = nil
            resultVerificationByScopeKey = [:]
            skillEvidenceByScopeKey = [:]
            skillEvidenceFailedScopeKeys = []
            connectionStale = false
            detailRefreshPendingAfterReconnect = false
            self.isFeatureDisabled = true
            isScopeDenied = false
            isLoading = false
            return
        }

        guard allowLoad, let repository else {
            isLoading = false
            if isOffline && repository != nil {
                loadGeneration &+= 1
                detailGeneration &+= 1
                resultVerifyTask?.cancel()
                resultVerifyTask = nil
                isLoadingDetail = false
                markConnectionStale()
                loadFailureKind = .offline
                loadErrorCode = "offline"
                loadError = "연결이 끊겨 작업 목록을 불러오지 못했어요."
            }
            return
        }

        loadGeneration &+= 1
        let gen = loadGeneration
        resultVerifyTask?.cancel()
        resultVerifyTask = nil
        isLoading = true
        loadFailureKind = nil
        self.isFeatureDisabled = false
        isScopeDenied = false
        defer {
            if loadGeneration == gen {
                isLoading = false
            }
        }

        do {
            let fetched = try await repository.fetchWorkTasks(sessionId: pmSessionId)
            guard loadGeneration == gen,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuth,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            if fetched.sessionId != pmSessionId
                || (expectedProjectId?.isEmpty == false && fetched.projectId != expectedProjectId) {
                view = nil
                selectedDetail = nil
                loadError = nil
                loadErrorCode = nil
                loadFailureKind = .scopeChanged
                resultVerificationByScopeKey = [:]
                skillEvidenceByScopeKey = [:]
                skillEvidenceFailedScopeKeys = []
                connectionStale = false
                detailRefreshPendingAfterReconnect = false
                hasResolvedInitialLoad = true
                isMismatchedOwner = true
                return
            }
            isMismatchedOwner = false
            isScopeDenied = false
            hasResolvedInitialLoad = true
            loadFailureKind = nil
            if loadError != nil && isWorkTaskSession {
                needsDetailConfirmation = true
            }
            loadError = nil
            loadErrorCode = nil
            connectionStale = false
            let activeScopeKeys = Set(fetched.tasks.map(\.scopeKey))
            let activeInspectedTaskId = inspectedTaskId
            let previousOpenDetailId = activeInspectedTaskId ?? selectedDetail?.task.id
            let isPreviewingExternalTask = activeInspectedTaskId != nil
            if forceReloadDetail {
                resultVerificationByScopeKey = [:]
                skillEvidenceByScopeKey = [:]
                skillEvidenceFailedScopeKeys = []
                if !isPreviewingExternalTask {
                    selectedDetail = nil
                }
            } else {
                resultVerificationByScopeKey = resultVerificationByScopeKey.filter { activeScopeKeys.contains($0.key) }
                skillEvidenceByScopeKey = skillEvidenceByScopeKey.filter { activeScopeKeys.contains($0.key) }
                skillEvidenceFailedScopeKeys = skillEvidenceFailedScopeKeys.filter { activeScopeKeys.contains($0) }
            }
            if let existingDetail = selectedDetail,
               existingDetail.task.id != activeInspectedTaskId,
               !fetched.tasks.contains(where: { $0.id == existingDetail.task.id && $0.scopeKey == existingDetail.task.scopeKey }) {
                selectedDetail = nil
            }
            view = fetched
            if !isWorkTaskSession, let count = fetched.pm?.answerCount {
                seenStore.recordSeen(
                    hostId: hostId,
                    authContextKey: resolvedAuth,
                    pmSessionId: pmSessionId,
                    answerCount: count
                )
            }
            var alreadyLoadedDetailTaskId: String? = nil
            if isWorkTaskSession {
                if let matched = fetched.tasks.first(where: { $0.sessionId == currentSessionId }) {
                    isUnlinkedWorkSession = false
                    if let openTaskId = activeInspectedTaskId, openTaskId != matched.id {
                        alreadyLoadedDetailTaskId = openTaskId
                        detailRefreshPendingAfterReconnect = false
                    } else {
                        alreadyLoadedDetailTaskId = matched.id
                        await loadDetailInternal(
                            taskId: matched.id,
                            hostId: hostId,
                            authContextKey: resolvedAuth,
                            pmSessionId: pmSessionId,
                            currentSessionId: currentSessionId,
                            repository: repository
                        )
                    }
                } else {
                    isUnlinkedWorkSession = true
                    if !isPreviewingExternalTask {
                        selectedDetail = nil
                    }
                    detailRefreshPendingAfterReconnect = false
                }
            } else if forceReloadDetail,
                      let openTaskId = previousOpenDetailId,
                      fetched.tasks.contains(where: { $0.id == openTaskId }) {
                alreadyLoadedDetailTaskId = openTaskId
                await loadDetailInternal(
                    taskId: openTaskId,
                    hostId: hostId,
                    authContextKey: resolvedAuth,
                    pmSessionId: pmSessionId,
                    currentSessionId: currentSessionId,
                    repository: repository
                )
            } else {
                detailRefreshPendingAfterReconnect = false
            }
            let pendingVerifyTasks = fetched.tasks.filter { task in
                if task.id == alreadyLoadedDetailTaskId {
                    return false
                }
                if task.requiresDetailResultVerification {
                    let existing = resultVerificationByScopeKey[task.scopeKey]
                    return existing != .present && existing != .missing
                }
                return forceReloadDetail && task.completion != .checks && task.sessionId?.isEmpty == false
            }
            if !pendingVerifyTasks.isEmpty {
                resultVerifyTask = Task { [weak self] in
                    guard let self else { return }
                    for task in pendingVerifyTasks {
                        guard !Task.isCancelled,
                              self.loadGeneration == gen,
                              self.activeHostId == hostId,
                              self.activeAuthContextKey == resolvedAuth,
                              self.activePmSessionId == pmSessionId,
                              self.activeCurrentSessionId == currentSessionId else {
                            return
                        }
                        if !forceReloadDetail && task.requiresDetailResultVerification {
                            let existing = self.resultVerificationByScopeKey[task.scopeKey]
                            if existing == .present || existing == .missing {
                                continue
                            }
                        }
                        do {
                            let detail = try await repository.fetchWorkTaskDetail(sessionId: pmSessionId, taskId: task.id)
                            guard !Task.isCancelled,
                                  self.loadGeneration == gen,
                                  self.activeHostId == hostId,
                                  self.activeAuthContextKey == resolvedAuth,
                                  self.activePmSessionId == pmSessionId,
                                  self.activeCurrentSessionId == currentSessionId else {
                                return
                            }
                            if detail.task.scopeKey == task.scopeKey {
                                if task.requiresDetailResultVerification {
                                    self.resultVerificationByScopeKey[task.scopeKey] =
                                        PmWorkTaskResultVerification.resolve(task: task, detail: detail)
                                }
                                self.skillEvidenceFailedScopeKeys.remove(task.scopeKey)
                                if let evidence = detail.task.skillEvidence {
                                    self.skillEvidenceByScopeKey[task.scopeKey] = evidence
                                } else {
                                    self.skillEvidenceByScopeKey.removeValue(forKey: task.scopeKey)
                                }
                                if self.selectedDetail?.task.id == task.id {
                                    self.selectedDetail = detail
                                    self.detailError = nil
                                }
                            }
                        } catch is CancellationError {
                            return
                        } catch DomainError.noActiveProfile {
                            guard self.loadGeneration == gen else { return }
                            self.seenStore.reset()
                            self.resetContext()
                            return
                        } catch {
                            guard !Task.isCancelled,
                                  self.loadGeneration == gen,
                                  self.activeAuthContextKey == resolvedAuth,
                                  self.activePmSessionId == pmSessionId else {
                                return
                            }
                            if task.requiresDetailResultVerification {
                                self.resultVerificationByScopeKey[task.scopeKey] = .failed
                            }
                            self.skillEvidenceByScopeKey.removeValue(forKey: task.scopeKey)
                            self.skillEvidenceFailedScopeKeys.insert(task.scopeKey)
                            if self.selectedDetail?.task.id == task.id {
                                self.selectedDetail = nil
                                self.detailError = error.localizedDescription
                            }
                        }
                    }
                }
            }
        } catch is CancellationError {
            return
        } catch DomainError.noActiveProfile {
            guard loadGeneration == gen else { return }
            seenStore.reset()
            resetContext()
        } catch DomainError.serverRefused(let code, let message) {
            guard loadGeneration == gen,
                  activeAuthContextKey == resolvedAuth,
                  activePmSessionId == pmSessionId else {
                return
            }
            detailRefreshPendingAfterReconnect = false
            loadErrorCode = code
            switch code {
            case "capability_unavailable":
                view = nil
                selectedDetail = nil
                resultVerificationByScopeKey = [:]
                skillEvidenceByScopeKey = [:]
                skillEvidenceFailedScopeKeys = []
                loadError = nil
                loadErrorCode = nil
                loadFailureKind = nil
                hasResolvedInitialLoad = true
                self.isFeatureDisabled = true
            case "work_tasks_not_found":
                view = nil
                selectedDetail = nil
                loadError = nil
                loadErrorCode = nil
                loadFailureKind = nil
                hasResolvedInitialLoad = true
            case "session_not_found":
                view = nil
                selectedDetail = nil
                loadError = nil
                loadFailureKind = .scopeChanged
                hasResolvedInitialLoad = true
                isScopeDenied = true
            case "project_forbidden", "forbidden", "owner_required":
                view = nil
                selectedDetail = nil
                loadFailureKind = .scopeChanged
                hasResolvedInitialLoad = true
                isScopeDenied = true
                loadError = PmWorkTasksCopy.errorMessageKo(DomainError.serverRefused(code: code, message: message))
            default:
                loadFailureKind = .failed
                loadError = PmWorkTasksCopy.errorMessageKo(DomainError.serverRefused(code: code, message: message))
            }
        } catch {
            guard loadGeneration == gen,
                  activeAuthContextKey == resolvedAuth,
                  activePmSessionId == pmSessionId else {
                return
            }
            detailRefreshPendingAfterReconnect = false
            if Self.isOfflineTransportError(error) {
                markConnectionStale()
                loadErrorCode = "offline"
                loadFailureKind = .offline
                loadError = "연결이 끊겨 작업 목록을 불러오지 못했어요."
            } else {
                loadErrorCode = nil
                loadFailureKind = .failed
                loadError = PmWorkTasksCopy.errorMessageKo(error)
            }
        }
    }

    private static func isOfflineTransportError(_ error: Error) -> Bool {
        guard let urlError = error as? URLError else {
            return false
        }
        switch urlError.code {
        case .notConnectedToInternet, .networkConnectionLost, .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed, .dataNotAllowed:
            return true
        default:
            return false
        }
    }

    public func loadDetail(
        taskId: String,
        pmSessionIdOverride: String? = nil,
        hostIdOverride: String? = nil,
        authContextKeyOverride: String? = nil,
        currentSessionIdOverride: String? = nil,
        repository: (any PmWorkTasksRepository)?
    ) async {
        let resolvedPmSessionId = activePmSessionId
            ?? pmSessionIdOverride?.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let repository,
              let pmSessionId = resolvedPmSessionId,
              !pmSessionId.isEmpty,
              !isMismatchedOwner else {
            return
        }
        let resolvedHost = activeHostId ?? hostIdOverride
        let resolvedAuth = activeAuthContextKey ?? authContextKeyOverride ?? "offline"
        let resolvedCurrent = activeCurrentSessionId ?? currentSessionIdOverride ?? pmSessionId
        if activePmSessionId == nil {
            activeHostId = resolvedHost
            activePmSessionId = pmSessionId
            activeAuthContextKey = resolvedAuth
            activeCurrentSessionId = resolvedCurrent
        }
        await loadDetailInternal(
            taskId: taskId,
            hostId: activeHostId,
            authContextKey: activeAuthContextKey ?? resolvedAuth,
            pmSessionId: pmSessionId,
            currentSessionId: activeCurrentSessionId ?? resolvedCurrent,
            repository: repository
        )
    }

    private func loadDetailInternal(
        taskId: String,
        hostId: String?,
        authContextKey: String,
        pmSessionId: String,
        currentSessionId: String,
        repository: any PmWorkTasksRepository
    ) async {
        detailGeneration &+= 1
        let gen = detailGeneration
        isLoadingDetail = true
        defer {
            if detailGeneration == gen {
                isLoadingDetail = false
            }
        }
        do {
            let detail = try await repository.fetchWorkTaskDetail(sessionId: pmSessionId, taskId: taskId)
            guard detailGeneration == gen,
                  activeHostId == hostId,
                  activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            detailError = nil
            selectedDetail = detail
            connectionStale = false
            detailRefreshPendingAfterReconnect = false
            if detail.task.requiresDetailResultVerification {
                resultVerificationByScopeKey[detail.task.scopeKey] =
                    PmWorkTaskResultVerification.resolve(task: detail.task, detail: detail)
            }
            skillEvidenceFailedScopeKeys.remove(detail.task.scopeKey)
            if let evidence = detail.task.skillEvidence {
                skillEvidenceByScopeKey[detail.task.scopeKey] = evidence
            } else {
                skillEvidenceByScopeKey.removeValue(forKey: detail.task.scopeKey)
            }
            if activeTaskDetail != nil {
                needsDetailConfirmation = false
            }
            if activeIsWorkTaskSession && detail.attempts.contains(where: { $0.sessionId == currentSessionId }) {
                isPastAttempt = true
            }
        } catch is CancellationError {
            return
        } catch DomainError.noActiveProfile {
            guard detailGeneration == gen else { return }
            seenStore.reset()
            resetContext()
        } catch {
            guard detailGeneration == gen,
                  activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId else {
                return
            }
            detailRefreshPendingAfterReconnect = false
            if let failedTask = tasks.first(where: { $0.id == taskId }) {
                if failedTask.requiresDetailResultVerification {
                    resultVerificationByScopeKey[failedTask.scopeKey] = .failed
                }
                skillEvidenceByScopeKey.removeValue(forKey: failedTask.scopeKey)
                skillEvidenceFailedScopeKeys.insert(failedTask.scopeKey)
            }
            detailError = PmWorkTasksCopy.errorMessageKo(error)
        }
    }

    public func handleRealtimeEvent(
        _ event: PmWorkTasksStreamEvent,
        expectedProjectId: String?,
        repository: (any PmWorkTasksRepository)?,
        allowLoad: Bool
    ) async {
        guard let pmSessionId = activePmSessionId,
              let currentSessionId = activeCurrentSessionId else {
            return
        }
        switch event {
        case .updated(let payload):
            guard allowLoad, repository != nil else { return }
            guard payload.matches(sessionId: pmSessionId) else { return }
            if let expectedProjectId, !expectedProjectId.isEmpty, payload.projectId != expectedProjectId {
                return
            }
            let needsForcedReload = connectionStale || detailRefreshPendingAfterReconnect
            if payload.revision == view?.revision && !needsForcedReload {
                return
            }
            await load(
                hostId: activeHostId,
                authContextKey: activeAuthContextKey,
                expectedProjectId: expectedProjectId,
                pmSessionId: pmSessionId,
                currentSessionId: currentSessionId,
                isWorkTaskSession: activeIsWorkTaskSession,
                repository: repository,
                allowLoad: true,
                isKnownPastAttempt: isPastAttempt,
                forceReloadDetail: needsForcedReload
            )
        case .resync:
            guard allowLoad, repository != nil else { return }
            await forceRefreshAfterReconnect(
                expectedProjectId: expectedProjectId,
                repository: repository,
                allowLoad: true
            )
        case .disconnected:
            markConnectionStale()
        }
    }

    public func continuePmTeam(
        canMutate: Bool,
        repository: (any PmWorkTasksRepository)?,
        onContinued: (@MainActor () -> Void)? = nil
    ) async {
        guard !isContinuingPmTeam else { return }
        clearActionFeedback()
        guard canMutate,
              busyTaskId == nil,
              busyRequestId == nil,
              !isMismatchedOwner,
              !isPastAttempt,
              let pmSessionId = activePmSessionId,
              let authContextKey = activeAuthContextKey,
              let currentSessionId = activeCurrentSessionId,
              let repository else {
            pmTeamContinueError = "지금 상태에서는 팀 작업을 이어 할 수 없어요."
            return
        }
        isContinuingPmTeam = true
        defer {
            isContinuingPmTeam = false
        }
        do {
            _ = try await repository.continuePmTeam(sessionId: pmSessionId)
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            pmTeamContinueError = nil
            actionNotice = "팀 작업을 이어서 시작했어요."
            await load(
                hostId: activeHostId,
                authContextKey: authContextKey,
                expectedProjectId: activeProjectId,
                pmSessionId: pmSessionId,
                currentSessionId: currentSessionId,
                isWorkTaskSession: activeIsWorkTaskSession,
                repository: repository,
                allowLoad: true,
                isKnownPastAttempt: isPastAttempt,
                forceReloadDetail: true
            )
            onContinued?()
        } catch is CancellationError {
            return
        } catch {
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId else {
                return
            }
            pmTeamContinueError = PmWorkTasksCopy.errorMessageKo(error)
        }
    }

    public func setPaused(
        _ paused: Bool,
        task: PmWorkTask,
        canMutate: Bool,
        repository: (any PmWorkTasksRepository)?,
        onMutated: (() -> Void)? = nil
    ) async {
        clearActionFeedback()
        guard canMutate,
              busyTaskId == nil,
              busyRequestId == nil,
              !isMismatchedOwner,
              !isPastAttempt,
              let pmSessionId = activePmSessionId,
              let authContextKey = activeAuthContextKey,
              let currentSessionId = activeCurrentSessionId,
              let repository else {
            actionError = "지금 상태에서는 작업을 바꿀 수 없어요."
            return
        }
        let allowed = paused ? task.canPause : task.canResume
        guard allowed else {
            actionError = paused ? "지금 상태에서는 멈출 수 없어요." : "지금 상태에서는 이어 갈 수 없어요."
            return
        }
        busyTaskId = task.id
        defer {
            if busyTaskId == task.id {
                busyTaskId = nil
            }
        }
        do {
            let updated = paused
                ? try await repository.pauseWorkTask(sessionId: pmSessionId, taskId: task.id)
                : try await repository.resumeWorkTask(sessionId: pmSessionId, taskId: task.id)
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            if let existing = view {
                let nextTasks = existing.tasks.map { $0.id == updated.id ? updated : $0 }
                view = PmWorkTasksView(
                    schema: existing.schema,
                    sessionId: existing.sessionId,
                    projectId: existing.projectId,
                    revision: existing.revision,
                    pm: existing.pm,
                    tasks: nextTasks
                )
            }
            if let detail = selectedDetail, detail.task.id == updated.id {
                selectedDetail = PmWorkTaskDetail(
                    task: updated,
                    request: detail.request,
                    result: detail.result,
                    attempts: detail.attempts,
                    hasAttemptsField: detail.hasAttemptsField,
                    childItems: detail.childItems
                )
            }
            actionNotice = paused ? "작업을 멈췄어요." : "작업을 다시 이어 갔어요."
            await load(
                hostId: activeHostId,
                authContextKey: authContextKey,
                expectedProjectId: activeProjectId,
                pmSessionId: pmSessionId,
                currentSessionId: currentSessionId,
                isWorkTaskSession: activeIsWorkTaskSession,
                repository: repository,
                allowLoad: true,
                isKnownPastAttempt: isPastAttempt
            )
            onMutated?()
        } catch is CancellationError {
            return
        } catch {
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId else {
                return
            }
            actionError = PmWorkTasksCopy.errorMessageKo(error)
        }
    }

    public func respondApproval(
        request: PmWorkTaskRequestDetail,
        decision: ApprovalResolution,
        denialReason: String?,
        canMutate: Bool,
        inboxRepository: (any InboxRepository)?,
        workTasksRepository: (any PmWorkTasksRepository)?,
        onMutated: (() -> Void)? = nil
    ) async {
        clearActionFeedback()
        guard canMutate,
              busyRequestId == nil,
              busyTaskId == nil,
              !isMismatchedOwner,
              !isPastAttempt,
              !isUnlinkedWorkSession,
              !isWorkSessionWriteLocked,
              let authContextKey = activeAuthContextKey,
              let pmSessionId = activePmSessionId,
              let currentSessionId = activeCurrentSessionId,
              let detail = activeTaskDetail,
              detail.request?.id == request.id,
              let inboxRepository else {
            actionError = "지금 상태에서는 승인 응답을 보낼 수 없어요."
            return
        }
        guard let approval = request.toApprovalRequest(projectId: view?.projectId ?? activeProjectId) else {
            actionError = "발송 대상이나 본문 정보가 완전하지 않아 승인할 수 없어요."
            return
        }
        busyRequestId = request.id
        defer {
            if busyRequestId == request.id {
                busyRequestId = nil
            }
        }
        do {
            let outcome = try await inboxRepository.submitApprovalDecision(
                approval: approval,
                decision: decision,
                biometricAttested: false,
                denialReason: denialReason
            )
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            guard outcome.acceptedByServer else {
                actionError = outcome.refusalCode.map {
                    PmWorkTasksCopy.errorMessageKo(DomainError.serverRefused(code: $0, message: outcome.message))
                } ?? outcome.message
                return
            }
            actionNotice = decision == .approve ? "승인을 보냈어요." : "거절을 보냈어요."
            await load(
                hostId: activeHostId,
                authContextKey: authContextKey,
                expectedProjectId: activeProjectId,
                pmSessionId: pmSessionId,
                currentSessionId: currentSessionId,
                isWorkTaskSession: activeIsWorkTaskSession,
                repository: workTasksRepository,
                allowLoad: workTasksRepository != nil,
                isKnownPastAttempt: isPastAttempt
            )
            onMutated?()
        } catch is CancellationError {
            return
        } catch {
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId else {
                return
            }
            actionError = PmWorkTasksCopy.errorMessageKo(error)
        }
    }

    public func respondQuestion(
        request: PmWorkTaskRequestDetail,
        response: SessionQuestionResponse,
        canMutate: Bool,
        projectRepository: (any ProjectRepository)?,
        workTasksRepository: (any PmWorkTasksRepository)?,
        onMutated: (() -> Void)? = nil
    ) async {
        clearActionFeedback()
        guard canMutate,
              busyRequestId == nil,
              busyTaskId == nil,
              !isMismatchedOwner,
              !isPastAttempt,
              !isUnlinkedWorkSession,
              !isWorkSessionWriteLocked,
              let authContextKey = activeAuthContextKey,
              let pmSessionId = activePmSessionId,
              let currentSessionId = activeCurrentSessionId,
              let detail = activeTaskDetail,
              detail.request?.id == request.id,
              let targetSessionId = request.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !targetSessionId.isEmpty,
              targetSessionId == currentSessionId,
              let projectRepository else {
            actionError = "지금 상태에서는 답을 보낼 수 없어요."
            return
        }
        busyRequestId = request.id
        defer {
            if busyRequestId == request.id {
                busyRequestId = nil
            }
        }
        do {
            try await projectRepository.respondToSessionQuestion(
                sessionId: targetSessionId,
                requestId: request.id,
                response: response
            )
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId,
                  activeCurrentSessionId == currentSessionId else {
                return
            }
            actionNotice = "답을 보냈어요."
            await load(
                hostId: activeHostId,
                authContextKey: authContextKey,
                expectedProjectId: activeProjectId,
                pmSessionId: pmSessionId,
                currentSessionId: currentSessionId,
                isWorkTaskSession: activeIsWorkTaskSession,
                repository: workTasksRepository,
                allowLoad: workTasksRepository != nil,
                isKnownPastAttempt: isPastAttempt
            )
            onMutated?()
        } catch is CancellationError {
            return
        } catch {
            guard activeAuthContextKey == authContextKey,
                  activePmSessionId == pmSessionId else {
                return
            }
            actionError = PmWorkTasksCopy.errorMessageKo(error)
        }
    }
}
