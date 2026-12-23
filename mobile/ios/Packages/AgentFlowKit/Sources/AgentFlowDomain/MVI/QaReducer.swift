import Foundation

public enum QaListFilter: String, CaseIterable, Sendable, Equatable, Hashable {
    case all
    case results
    case awaitingApproval
    case unfinished

    public var labelKo: String {
        switch self {
        case .all: return "전체"
        case .results: return "실행 결과"
        case .awaitingApproval: return "내 승인 대기"
        case .unfinished: return "안 끝남"
        }
    }
}

extension QaRequest {
    public var reportedResults: [QaAttempt] {
        guard state != .draft, !isDiscarded,
              attempts.allSatisfy({ $0.requestId == requestId }),
              Set(attempts.map(\.id)).count == attempts.count else { return [] }
        return QaPlatform.allCases.compactMap { platform in
            guard requiredPlatforms.contains(platform),
                  let latest = latestAttempt(for: platform),
                  latest.state == .reported, latest.result != nil else { return nil }
            return latest
        }
    }
}

public struct QaState: Sendable, Equatable {
    public var requests: [QaRequest]
    public var selectedRequestId: String?
    public var selectedPlatform: QaPlatform?
    public var selectedAttemptByPlatform: [QaPlatform: Int]
    public var resumeAnchor: QaResumeAnchor?
    public var sessionScope: MobileScope?
    public var filter: QaListFilter
    public var nodeOnline: Bool
    public var nodes: [QaNodeSummary]
    public var isLoading: Bool
    public var isSubmitting: Bool
    public var errorMessage: String?
    public var refusalCode: String?
    fileprivate var errorRequestId: String?

    public init(
        requests: [QaRequest] = [],
        selectedRequestId: String? = nil,
        selectedPlatform: QaPlatform? = nil,
        selectedAttemptByPlatform: [QaPlatform: Int] = [:],
        resumeAnchor: QaResumeAnchor? = nil,
        sessionScope: MobileScope? = nil,
        filter: QaListFilter = .all,
        nodeOnline: Bool = true,
        nodes: [QaNodeSummary] = [],
        isLoading: Bool = false,
        isSubmitting: Bool = false,
        errorMessage: String? = nil,
        refusalCode: String? = nil
    ) {
        self.requests = requests
        self.selectedRequestId = selectedRequestId
        self.selectedPlatform = selectedPlatform
        self.selectedAttemptByPlatform = selectedAttemptByPlatform
        self.resumeAnchor = resumeAnchor
        self.sessionScope = sessionScope
        self.filter = filter
        self.nodeOnline = nodeOnline
        self.nodes = nodes
        self.isLoading = isLoading
        self.isSubmitting = isSubmitting
        self.errorMessage = errorMessage
        self.refusalCode = refusalCode
    }

    public var canMutate: Bool {
        sessionScope == .standard
    }

    public func canApprove(_ request: QaRequest) -> Bool {
        canMutate && request.state == .draft && !request.isDiscarded
    }

    public func canDiscard(_ request: QaRequest) -> Bool {
        canMutate && request.state == .draft && !request.isDiscarded
    }

    public func canCancel(_ attempt: QaAttempt) -> Bool {
        guard canMutate, !attempt.isCancelInFlight else { return false }
        return [.queued, .leased, .running, .unknown].contains(attempt.state)
    }

    public func canRerun(_ request: QaRequest) -> Bool {
        canMutate && request.state != .draft && !request.isDiscarded
    }

    public var selectedRequest: QaRequest? {
        guard let selectedRequestId else { return nil }
        return requests.first { $0.requestId == selectedRequestId }
    }

    public var awaitingApprovalCount: Int {
        requests.filter { $0.state == .draft && !$0.isDiscarded }.count
    }

    public var unfinishedCount: Int {
        requests.filter { $0.state != .closed && !$0.isDiscarded && $0.overallVerdict != .pass }.count
    }

    public func count(for filter: QaListFilter) -> Int {
        switch filter {
        case .all: return requests.count
        case .results: return requests.filter { !$0.reportedResults.isEmpty }.count
        case .awaitingApproval: return awaitingApprovalCount
        case .unfinished: return unfinishedCount
        }
    }

    public var visibleRequests: [QaRequest] {
        switch filter {
        case .all: return requests
        case .results: return requests.filter { !$0.reportedResults.isEmpty }
        case .awaitingApproval: return requests.filter { $0.state == .draft && !$0.isDiscarded }
        case .unfinished: return requests.filter { $0.state != .closed && !$0.isDiscarded && $0.overallVerdict != .pass }
        }
    }

    public func requests(forBotId botId: String, runId: String?) -> [QaRequest] {
        requests.filter { request in
            if request.requestedByBotId == botId {
                return true
            }
            if let participants = request.participants, participants.contains(botId) {
                return true
            }
            if let runId, !runId.isEmpty, request.afRun == runId {
                return true
            }
            return false
        }
    }

    public func errorMessage(for requests: [QaRequest]) -> String? {
        guard let errorRequestId else { return errorMessage }
        return requests.contains { $0.requestId == errorRequestId } ? errorMessage : nil
    }

    fileprivate mutating func clearError() {
        errorMessage = nil
        refusalCode = nil
        errorRequestId = nil
    }

    public func displayedAttempt(for request: QaRequest, platform: QaPlatform) -> QaAttempt? {
        if let chosen = selectedAttemptByPlatform[platform],
           let match = request.attempt(for: platform, number: chosen) {
            return match
        }
        return request.latestAttempt(for: platform)
    }
}

public enum QaIntent: Sendable, Equatable {
    case updateScope(MobileScope?)
    case resetForConnectionChange
    case setNodeOnline(Bool)
    case loadNodes
    case nodesLoaded(QaNodesSnapshot)
    case load(projectId: String?, afRun: String?)
    case restoreResumeAnchor
    case resumeAnchorRestored(QaResumeAnchor?)
    case resumeFromBackgroundOrReconnect
    case requestsLoaded([QaRequest])
    case requestLoaded(QaRequest)
    case loadFailed(code: String?, message: String, requestId: String? = nil)
    case selectFilter(QaListFilter)
    case selectRequest(requestId: String, afRun: String, platform: QaPlatform?, attempt: Int?)
    case selectAttempt(platform: QaPlatform, attempt: Int)
    case handlePushPayload(QaPushNotificationPayload)
    case approve(QaRequest)
    case discard(QaRequest)
    case cancel(requestId: String, platform: QaPlatform, attempt: Int)
    case rerun(requestId: String, platform: QaPlatform)
    case attemptUpdated(QaAttempt)
    case mutationFailed(code: String?, message: String, requestId: String? = nil)
    case clearError
}

public enum QaEffect: Sendable, Equatable {
    case restoreResumeAnchor
    case persistResumeAnchor(QaResumeAnchor)
    case clearResumeAnchor
    case fetchQaNodes
    case fetchQaRequests(projectId: String?, afRun: String?)
    case fetchQaRequest(requestId: String)
    case approveQaRequest(requestId: String, expectedPayloadSha256: String)
    case discardQaRequest(requestId: String)
    case cancelQaAttempt(requestId: String, platform: QaPlatform, attempt: Int)
    case rerunQaPlatform(requestId: String, platform: QaPlatform)
}

public struct QaReducer: MviReducer {
    public init() {}

    public func reduce(
        state: QaState,
        intent: QaIntent
    ) -> ReduceResult<QaState, QaEffect> {
        var next = state
        switch intent {
        case .updateScope(let scope):
            next.sessionScope = scope
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            return ReduceResult(state: QaState(sessionScope: next.sessionScope), effects: [.clearResumeAnchor])

        case .setNodeOnline(let online):
            next.nodeOnline = online
            return ReduceResult(state: next)

        case .loadNodes:
            return ReduceResult(state: next, effects: [.fetchQaNodes])

        case .nodesLoaded(let snapshot):
            next.nodes = snapshot.nodes
            if !snapshot.nodes.isEmpty {
                next.nodeOnline = snapshot.anyOnline
            }
            return ReduceResult(state: next)

        case .load(let projectId, let afRun):
            next.isLoading = true
            next.clearError()
            return ReduceResult(state: next, effects: [.fetchQaRequests(projectId: projectId, afRun: afRun)])

        case .restoreResumeAnchor:
            return ReduceResult(state: next, effects: [.restoreResumeAnchor])

        case .resumeAnchorRestored(let anchor):
            guard let anchor else { return ReduceResult(state: next) }
            next.resumeAnchor = anchor
            next.selectedRequestId = anchor.requestId
            next.selectedPlatform = anchor.platform
            if let platform = anchor.platform, let attempt = anchor.attempt {
                next.selectedAttemptByPlatform[platform] = attempt
            }
            return ReduceResult(state: next)

        case .resumeFromBackgroundOrReconnect:
            guard let anchor = next.resumeAnchor else {
                next.isLoading = true
                return ReduceResult(state: next, effects: [.fetchQaRequests(projectId: nil, afRun: nil)])
            }
            next.selectedRequestId = anchor.requestId
            next.selectedPlatform = anchor.platform
            if let platform = anchor.platform, let attempt = anchor.attempt {
                next.selectedAttemptByPlatform[platform] = attempt
            }
            next.isLoading = true
            let afRunFilter = anchor.afRun.isEmpty ? nil : anchor.afRun
            return ReduceResult(
                state: next,
                effects: [
                    .fetchQaRequest(requestId: anchor.requestId),
                    .fetchQaRequests(projectId: nil, afRun: afRunFilter)
                ]
            )

        case .requestsLoaded(let requests):
            next.isLoading = false
            next.requests = requests
            if let online = requests.compactMap(\.nodeOnline).last {
                next.nodeOnline = online
            }
            next.clearError()
            return ReduceResult(state: next)

        case .requestLoaded(let request):
            next.isLoading = false
            next.isSubmitting = false
            next.clearError()
            if let online = request.nodeOnline {
                next.nodeOnline = online
            }
            if let idx = next.requests.firstIndex(where: { $0.requestId == request.requestId }) {
                next.requests[idx] = request
            } else {
                next.requests.insert(request, at: 0)
            }
            if next.selectedRequestId == request.requestId {
                let currentPlatform = next.selectedPlatform ?? request.requiredPlatforms.first
                let currentAttempt = currentPlatform.flatMap { next.selectedAttemptByPlatform[$0] ?? request.latestAttempt(for: $0)?.attempt }
                let anchor = QaResumeAnchor(
                    afRun: request.afRun,
                    requestId: request.requestId,
                    platform: currentPlatform,
                    attempt: currentAttempt
                )
                next.resumeAnchor = anchor
                return ReduceResult(state: next, effects: [.persistResumeAnchor(anchor)])
            }
            return ReduceResult(state: next)

        case .loadFailed(let code, let message, let requestId):
            next.errorRequestId = requestId
            next.isLoading = false
            next.refusalCode = code
            next.errorMessage = code.map { UserFacingCopy.refusalMessageKo(code: $0, fallback: message) } ?? message
            return ReduceResult(state: next)

        case .selectFilter(let filter):
            next.filter = filter
            return ReduceResult(state: next)

        case .selectRequest(let requestId, let afRun, let platform, let attempt):
            next.selectedRequestId = requestId
            next.selectedPlatform = platform
            if let platform, let attempt {
                next.selectedAttemptByPlatform[platform] = attempt
            }
            let anchor = QaResumeAnchor(afRun: afRun, requestId: requestId, platform: platform, attempt: attempt)
            next.resumeAnchor = anchor
            return ReduceResult(state: next, effects: [.persistResumeAnchor(anchor), .fetchQaRequest(requestId: requestId)])

        case .selectAttempt(let platform, let attempt):
            next.selectedPlatform = platform
            next.selectedAttemptByPlatform[platform] = attempt
            if let requestId = next.selectedRequestId {
                let afRun = next.selectedRequest?.afRun ?? next.resumeAnchor?.afRun ?? ""
                let anchor = QaResumeAnchor(afRun: afRun, requestId: requestId, platform: platform, attempt: attempt)
                next.resumeAnchor = anchor
                return ReduceResult(state: next, effects: [.persistResumeAnchor(anchor)])
            }
            return ReduceResult(state: next)

        case .handlePushPayload(let payload):
            let anchor = payload.resumeAnchor
            next.selectedRequestId = anchor.requestId
            next.selectedPlatform = anchor.platform
            if let platform = anchor.platform, let attempt = anchor.attempt {
                next.selectedAttemptByPlatform[platform] = attempt
            }
            next.resumeAnchor = anchor
            next.isLoading = true
            return ReduceResult(
                state: next,
                effects: [.persistResumeAnchor(anchor), .fetchQaRequest(requestId: anchor.requestId)]
            )

        case .approve(let request):
            guard next.canMutate else {
                return refuseReadonly(&next)
            }
            guard !next.isSubmitting, request.state == .draft, !request.isDiscarded else {
                return ReduceResult(state: next)
            }
            next.isSubmitting = true
            next.clearError()
            return ReduceResult(
                state: next,
                effects: [.approveQaRequest(requestId: request.requestId, expectedPayloadSha256: request.payloadSha256)]
            )

        case .discard(let request):
            guard next.canMutate else {
                return refuseReadonly(&next)
            }
            guard !next.isSubmitting, request.state == .draft, !request.isDiscarded else {
                return ReduceResult(state: next)
            }
            next.isSubmitting = true
            next.clearError()
            return ReduceResult(
                state: next,
                effects: [.discardQaRequest(requestId: request.requestId)]
            )

        case .cancel(let requestId, let platform, let attempt):
            guard next.canMutate else {
                return refuseReadonly(&next)
            }
            guard !next.isSubmitting else { return ReduceResult(state: next) }
            next.isSubmitting = true
            next.clearError()
            return ReduceResult(
                state: next,
                effects: [.cancelQaAttempt(requestId: requestId, platform: platform, attempt: attempt)]
            )

        case .rerun(let requestId, let platform):
            guard next.canMutate else {
                return refuseReadonly(&next)
            }
            guard !next.isSubmitting else { return ReduceResult(state: next) }
            next.isSubmitting = true
            next.clearError()
            return ReduceResult(
                state: next,
                effects: [.rerunQaPlatform(requestId: requestId, platform: platform)]
            )

        case .attemptUpdated(let updated):
            next.isSubmitting = false
            next.clearError()
            if let idx = next.requests.firstIndex(where: { $0.requestId == updated.requestId }) {
                next.requests[idx] = next.requests[idx].replacing(attempt: updated)
            }
            next.selectedPlatform = updated.platform
            next.selectedAttemptByPlatform[updated.platform] = updated.attempt
            if next.selectedRequestId == updated.requestId {
                let afRun = next.selectedRequest?.afRun ?? next.resumeAnchor?.afRun ?? ""
                let anchor = QaResumeAnchor(afRun: afRun, requestId: updated.requestId, platform: updated.platform, attempt: updated.attempt)
                next.resumeAnchor = anchor
                return ReduceResult(state: next, effects: [.persistResumeAnchor(anchor)])
            }
            return ReduceResult(state: next)

        case .mutationFailed(let code, let message, let requestId):
            next.errorRequestId = requestId
            next.isSubmitting = false
            next.refusalCode = code
            next.errorMessage = code.map { UserFacingCopy.refusalMessageKo(code: $0, fallback: message) } ?? message
            return ReduceResult(state: next)

        case .clearError:
            next.clearError()
            return ReduceResult(state: next)
        }
    }

    private func refuseReadonly(_ state: inout QaState) -> ReduceResult<QaState, QaEffect> {
        state.errorRequestId = nil
        state.refusalCode = "mobile_scope_denied"
        state.errorMessage = UserFacingCopy.refusalMessageKo(code: "mobile_scope_denied", fallback: "")
        return ReduceResult(state: state)
    }
}
