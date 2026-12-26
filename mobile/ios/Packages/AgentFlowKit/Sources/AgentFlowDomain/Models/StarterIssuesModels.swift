import Foundation

public enum StarterIssuesContract {
    public static let capabilityId = "sessions.starter_issues"
    public static let defaultLimit = 3
    public static let maxLimit = 3
    public static let defaultStaleAfterSec = 900
    public static let maxTitleChars = 140
}

public enum StarterIssuesStatus: String, Sendable, Equatable, Hashable, Codable {
    case ok = "ok"
    case stale = "stale"
    case unlinked = "unlinked"
    case syncFailed = "sync_failed"
    case neverSynced = "never_synced"
}

public enum StarterIssueRevalidationStatus: String, Sendable, Equatable, Hashable, Codable {
    case ok = "ok"
    case stale = "stale"
    case unlinked = "unlinked"
    case syncFailed = "sync_failed"
    case neverSynced = "never_synced"
    case repoMismatch = "repo_mismatch"
    case closed = "closed"
    case notFound = "not_found"
    case notLinked = "not_linked"
}

public enum StarterIssueReasonKind: String, Sendable, Equatable, Hashable, Codable {
    case needsConfirmation = "needs_confirmation"
    case failedWork = "failed_work"
    case linkedOpen = "linked_open"

    public var rank: Int {
        switch self {
        case .needsConfirmation:
            return 0
        case .failedWork:
            return 1
        case .linkedOpen:
            return 2
        }
    }

    public var labelKo: String {
        switch self {
        case .needsConfirmation:
            return "확인 필요"
        case .failedWork:
            return "실패한 작업"
        case .linkedOpen:
            return "열린 이슈"
        }
    }
}

public enum StarterIssueLinkSource: String, Sendable, Equatable, Hashable, Codable {
    case session = "session"
    case workItem = "work_item"
    case sessionAndWorkItem = "session_and_work_item"
}

public struct StarterIssueItem: Identifiable, Sendable, Equatable, Hashable {
    public let repo: String
    public let number: Int
    public let title: String
    public let state: String
    public let reasonKind: StarterIssueReasonKind
    public let lastActivityAt: String
    public let latestSessionId: String?
    public let latestSessionTitle: String?
    public let linkedSessionCount: Int
    public let linkSource: StarterIssueLinkSource

    public var id: String {
        "\(repo)#\(number)"
    }

    public var isOpenState: Bool {
        state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "open"
    }

    public init(
        repo: String,
        number: Int,
        title: String,
        state: String,
        reasonKind: StarterIssueReasonKind,
        lastActivityAt: String,
        latestSessionId: String?,
        latestSessionTitle: String?,
        linkedSessionCount: Int,
        linkSource: StarterIssueLinkSource
    ) {
        self.repo = repo.trimmingCharacters(in: .whitespacesAndNewlines)
        self.number = number
        self.title = StarterIssuesDraftPolicy.sanitizedPlainTextTitle(title)
        self.state = state.trimmingCharacters(in: .whitespacesAndNewlines)
        self.reasonKind = reasonKind
        self.lastActivityAt = lastActivityAt.trimmingCharacters(in: .whitespacesAndNewlines)
        self.latestSessionId = latestSessionId?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.latestSessionTitle = latestSessionTitle.map(StarterIssuesDraftPolicy.sanitizedPlainTextTitle)?.nilIfEmpty
        self.linkedSessionCount = max(0, linkedSessionCount)
        self.linkSource = linkSource
    }
}

public struct StarterIssuesListResult: Sendable, Equatable {
    public let status: StarterIssuesStatus
    public let repo: String?
    public let syncedAt: String?
    public let staleAfterSec: Int
    public let items: [StarterIssueItem]

    public init(
        status: StarterIssuesStatus,
        repo: String?,
        syncedAt: String?,
        staleAfterSec: Int,
        items: [StarterIssueItem]
    ) {
        self.status = status
        self.repo = repo?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.syncedAt = syncedAt?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.staleAfterSec = max(1, staleAfterSec)
        if status == .ok {
            let validItems = items.filter { !$0.repo.isEmpty && $0.number > 0 && $0.isOpenState }
            self.items = Array(validItems.prefix(StarterIssuesContract.maxLimit))
        } else {
            self.items = []
        }
    }
}

public struct StarterIssueRevalidationResult: Sendable, Equatable {
    public let valid: Bool
    public let status: StarterIssueRevalidationStatus
    public let repo: String?
    public let number: Int
    public let syncedAt: String?
    public let staleAfterSec: Int
    public let item: StarterIssueItem?

    public var isSendAllowed: Bool {
        valid && status == .ok && item != nil && item?.isOpenState == true && number > 0
    }

    public init(
        valid: Bool,
        status: StarterIssueRevalidationStatus,
        repo: String?,
        number: Int,
        syncedAt: String?,
        staleAfterSec: Int,
        item: StarterIssueItem?
    ) {
        let normalizedValid = valid && status == .ok && item != nil && item?.isOpenState == true && number > 0
        self.valid = normalizedValid
        self.status = status
        self.repo = repo?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.number = number
        self.syncedAt = syncedAt?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.staleAfterSec = max(1, staleAfterSec)
        self.item = normalizedValid ? item : nil
    }
}

public struct StarterIssueRef: Sendable, Equatable, Hashable {
    public let projectId: String
    public let repo: String
    public let number: Int
    public let hostId: String

    public init(projectId: String, repo: String, number: Int, hostId: String) {
        self.projectId = projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        self.repo = repo.trimmingCharacters(in: .whitespacesAndNewlines)
        self.number = number
        self.hostId = hostId.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

public enum StarterIssueSendBlockReason: Sendable, Equatable {
    case unsupported
    case unauthorized
    case readonlyScope
    case projectForbidden
    case hostModeBlocked(code: String)
    case invalidIssue(StarterIssueRevalidationStatus)
    case hostContextChanged
    case transportOrDecodeFailure(String)

    public var userFacingMessageKo: String {
        switch self {
        case .unsupported:
            return "현재 서버에서는 이어서 확인할 이슈 기능을 지원하지 않습니다."
        case .unauthorized:
            return "인증이 만료되었습니다. 다시 연결한 뒤 직접 재시도하세요."
        case .readonlyScope:
            return "읽기 전용 연결에서는 새 대화를 시작하거나 전송할 수 없습니다."
        case .projectForbidden:
            return "이 프로젝트에 접근할 권한이 없습니다."
        case .hostModeBlocked(let code):
            switch code {
            case "host_boot_hold":
                return "호스트가 부팅 보류 상태여서 전송할 수 없습니다."
            case "quarantine":
                return "호스트가 격리 상태여서 전송할 수 없습니다."
            case "adopting":
                return "호스트가 전환 중이어서 전송할 수 없습니다."
            case "estop_active":
                return "긴급 정지가 켜져 있어 전송할 수 없습니다."
            default:
                if let accountMessage = ProviderAccountErrorClassifier.messageKo(statusCode: nil, code: code) {
                    return accountMessage
                }
                return "호스트 정책(\(code))으로 인해 전송이 차단되었습니다."
            }
        case .invalidIssue(let status):
            switch status {
            case .closed:
                return "선택한 이슈가 이미 닫혔습니다. 초안은 유지되며 이슈 선택만 해제했습니다."
            case .notFound:
                return "선택한 이슈를 찾을 수 없습니다. 초안은 유지되며 이슈 선택만 해제했습니다."
            case .notLinked:
                return "이슈와 현재 프로젝트의 연결이 해제되었습니다. 초안은 유지되며 이슈 선택만 해제했습니다."
            case .repoMismatch:
                return "프로젝트 저장소가 변경되었습니다. 초안은 유지되며 이슈 선택만 해제했습니다."
            case .stale:
                return "이슈 목록이 오래되어 다시 확인이 필요합니다. 초안은 유지됩니다."
            case .unlinked:
                return "프로젝트에 연결된 GitHub 저장소가 없습니다. 초안은 유지됩니다."
            case .syncFailed:
                return "이슈 동기화에 실패해 확인할 수 없습니다. 초안은 유지됩니다."
            case .neverSynced:
                return "아직 이슈 동기화 이력이 없습니다. 초안은 유지됩니다."
            case .ok:
                return "이슈 상태를 다시 확인해 주세요."
            }
        case .hostContextChanged:
            return "연결된 호스트 또는 프로젝트가 바뀌어 이전 요청을 취소했습니다."
        case .transportOrDecodeFailure(let detail):
            return detail.isEmpty ? "이슈 상태를 확인하지 못했습니다." : detail
        }
    }
}

public struct StarterUsagePreset: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let draftText: String

    public init(id: String, title: String, draftText: String) {
        self.id = id
        self.title = title
        self.draftText = draftText
    }
}

public struct StarterComposerContext: Sendable, Equatable {
    public let draftText: String
    public let attachmentCount: Int
    public let isComposingIME: Bool
    public let hasConflict: Bool
    public let isSending: Bool
    public let isRecovering: Bool

    public var canInsertStarter: Bool {
        draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            && attachmentCount == 0
            && !isComposingIME
            && !hasConflict
            && !isSending
            && !isRecovering
    }

    public init(
        draftText: String,
        attachmentCount: Int = 0,
        isComposingIME: Bool = false,
        hasConflict: Bool = false,
        isSending: Bool = false,
        isRecovering: Bool = false
    ) {
        self.draftText = draftText
        self.attachmentCount = max(0, attachmentCount)
        self.isComposingIME = isComposingIME
        self.hasConflict = hasConflict
        self.isSending = isSending
        self.isRecovering = isRecovering
    }
}

public struct StarterDraftFillResult: Sendable, Equatable {
    public let draftText: String
    public let selectedIssueRef: StarterIssueRef?
    public let didFill: Bool
    public let shouldAutoSend: Bool

    public init(
        draftText: String,
        selectedIssueRef: StarterIssueRef?,
        didFill: Bool
    ) {
        self.draftText = draftText
        self.selectedIssueRef = selectedIssueRef
        self.didFill = didFill
        self.shouldAutoSend = false
    }
}

public enum StarterPreSendDecision: Sendable, Equatable {
    case allowed(issue: StarterIssueItem, ref: StarterIssueRef)
    case blocked(
        reason: StarterIssueSendBlockReason,
        preservedDraft: String,
        preservedAttachmentCount: Int,
        clearedIssueRef: Bool
    )
}

public enum StarterIssuesLoadState: Sendable, Equatable {
    case idle
    case unsupported
    case loading
    case loaded(StarterIssuesListResult)
    case failed(StarterIssueSendBlockReason)
}

public struct StarterIssuesCardState: Sendable, Equatable {
    public var hostId: String?
    public var projectId: String?
    public var requestGeneration: UInt64
    public var loadState: StarterIssuesLoadState
    public var selectedIssueRef: StarterIssueRef?
    public var lastBlockReason: StarterIssueSendBlockReason?

    public init(
        hostId: String? = nil,
        projectId: String? = nil,
        requestGeneration: UInt64 = 0,
        loadState: StarterIssuesLoadState = .idle,
        selectedIssueRef: StarterIssueRef? = nil,
        lastBlockReason: StarterIssueSendBlockReason? = nil
    ) {
        self.hostId = hostId
        self.projectId = projectId
        self.requestGeneration = requestGeneration
        self.loadState = loadState
        self.selectedIssueRef = selectedIssueRef
        self.lastBlockReason = lastBlockReason
    }
}

public enum StarterIssuesDraftPolicy {
    public static func sanitizedPlainTextTitle(_ raw: String) -> String {
        var scalars: [UnicodeScalar] = []
        scalars.reserveCapacity(min(raw.unicodeScalars.count, StarterIssuesContract.maxTitleChars))
        var previousWasSpace = false
        for scalar in raw.unicodeScalars {
            let value = scalar.value
            if scalar == "\n" || scalar == "\r" || scalar == "\t" {
                if !previousWasSpace {
                    scalars.append(" ")
                    previousWasSpace = true
                }
                continue
            }
            if value < 0x20 || value == 0x7F {
                continue
            }
            let isSpace = scalar == " "
            if isSpace && previousWasSpace {
                continue
            }
            scalars.append(scalar)
            previousWasSpace = isSpace
        }
        let collapsed = String(String.UnicodeScalarView(scalars))
            .trimmingCharacters(in: .whitespacesAndNewlines)
        if collapsed.count <= StarterIssuesContract.maxTitleChars {
            return collapsed
        }
        return String(collapsed.prefix(StarterIssuesContract.maxTitleChars))
    }

    public static func questionDraft(for issueNumber: Int) -> String? {
        guard issueNumber > 0 else { return nil }
        return "#\(issueNumber) 이슈의 현재 상태와 다음 작업을 확인해 주세요."
    }

    public static func applyUsageStarter(
        _ preset: StarterUsagePreset,
        to context: StarterComposerContext,
        instantSendEnabled: Bool
    ) -> StarterDraftFillResult {
        _ = instantSendEnabled
        let candidate = preset.draftText.trimmingCharacters(in: .whitespacesAndNewlines)
        guard context.canInsertStarter, !candidate.isEmpty else {
            return StarterDraftFillResult(
                draftText: context.draftText,
                selectedIssueRef: nil,
                didFill: false
            )
        }
        return StarterDraftFillResult(
            draftText: candidate,
            selectedIssueRef: nil,
            didFill: true
        )
    }

    public static func applyIssueSelection(
        _ item: StarterIssueItem,
        projectId: String,
        hostId: String,
        to context: StarterComposerContext,
        instantSendEnabled: Bool
    ) -> StarterDraftFillResult {
        _ = instantSendEnabled
        let normalizedProject = projectId.trimmingCharacters(in: .whitespacesAndNewlines)
        let normalizedHost = hostId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard context.canInsertStarter,
              !normalizedProject.isEmpty,
              !normalizedHost.isEmpty,
              !item.repo.isEmpty,
              item.isOpenState,
              let draft = questionDraft(for: item.number) else {
            return StarterDraftFillResult(
                draftText: context.draftText,
                selectedIssueRef: nil,
                didFill: false
            )
        }
        let ref = StarterIssueRef(
            projectId: normalizedProject,
            repo: item.repo,
            number: item.number,
            hostId: normalizedHost
        )
        return StarterDraftFillResult(
            draftText: draft,
            selectedIssueRef: ref,
            didFill: true
        )
    }

    public static func evaluatePreSendRevalidation(
        result: StarterIssueRevalidationResult,
        expectedRef: StarterIssueRef,
        draftText: String,
        attachmentCount: Int
    ) -> StarterPreSendDecision {
        guard result.isSendAllowed,
              let item = result.item,
              item.number == expectedRef.number,
              item.repo.caseInsensitiveCompare(expectedRef.repo) == .orderedSame else {
            let status: StarterIssueRevalidationStatus = result.status == .ok ? .repoMismatch : result.status
            return .blocked(
                reason: .invalidIssue(status),
                preservedDraft: draftText,
                preservedAttachmentCount: max(0, attachmentCount),
                clearedIssueRef: true
            )
        }
        return .allowed(issue: item, ref: expectedRef)
    }

    public static func blockPreSend(
        reason: StarterIssueSendBlockReason,
        draftText: String,
        attachmentCount: Int
    ) -> StarterPreSendDecision {
        .blocked(
            reason: reason,
            preservedDraft: draftText,
            preservedAttachmentCount: max(0, attachmentCount),
            clearedIssueRef: true
        )
    }

    public static func isCapabilitySupported(schema: Int?, capabilityState: String?) -> Bool {
        guard schema == 1 else { return false }
        return capabilityState?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "available"
    }

    public static func shouldFetch(
        projectId: String?,
        capabilitiesSupported: Bool,
        isLocked: Bool
    ) -> Bool {
        guard capabilitiesSupported, !isLocked else { return false }
        guard let pid = projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !pid.isEmpty else {
            return false
        }
        return true
    }

    public static func classifyError(_ error: DomainError, forSend: Bool) -> StarterIssueSendBlockReason {
        switch error {
        case .noActiveProfile:
            return .hostContextChanged
        case .keychainLocked:
            return .transportOrDecodeFailure(error.userFacingMessageKo)
        case .unauthorized:
            return .unauthorized
        case .serverRefused(let rawCode, let message):
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            switch code {
            case "unauthorized", "sign_in_required":
                return .unauthorized
            case "readonly_scope", "mobile_readonly":
                return .readonlyScope
            case "project_forbidden", "forbidden":
                return .projectForbidden
            case "host_boot_hold", "quarantine", "adopting", "host_mode_blocked",
                 "estop_active", "scope_paused", "project_paused",
                 "provider_disabled", "model_not_allowed":
                return .hostModeBlocked(code: code)
            case "capability_unavailable", "not_implemented", "http_501":
                return .unsupported
            case "http_404":
                return .unsupported
            case "not_found":
                return forSend ? .invalidIssue(.notFound) : .unsupported
            default:
                if ProviderAccountErrorClassifier.messageKo(statusCode: nil, code: code) != nil {
                    return .hostModeBlocked(code: code)
                }
                return .transportOrDecodeFailure(message)
            }
        case .networkFailure(let message):
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if trimmed == "HTTP 404" || trimmed == "HTTP 501" {
                return .unsupported
            }
            if trimmed == "HTTP 401" {
                return .unauthorized
            }
            if trimmed == "HTTP 403" {
                return forSend ? .readonlyScope : .projectForbidden
            }
            if trimmed == "HTTP 409" {
                return .hostModeBlocked(code: "http_409")
            }
            return .transportOrDecodeFailure(trimmed)
        case .transportFailure(_, let message):
            return .transportOrDecodeFailure(message)
        case .invalidInput(let message):
            return .transportOrDecodeFailure(message)
        case .actionForbiddenOnMobile:
            return .readonlyScope
        case .biometricRequired, .biometricFailed, .approvalExpired:
            return .transportOrDecodeFailure(error.userFacingMessageKo)
        }
    }
}

public enum StarterIssuesStateReducer {
    public static func switchContext(
        state: inout StarterIssuesCardState,
        hostId: String?,
        projectId: String?,
        capabilitiesSupported: Bool,
        isLocked: Bool
    ) -> UInt64? {
        let normalizedHost = hostId?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        let normalizedProject = projectId?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        state.requestGeneration &+= 1
        state.hostId = normalizedHost
        state.projectId = normalizedProject
        state.selectedIssueRef = nil
        state.lastBlockReason = nil

        guard !isLocked, normalizedHost != nil else {
            state.loadState = .idle
            return nil
        }
        guard capabilitiesSupported else {
            state.loadState = .unsupported
            return nil
        }
        guard normalizedProject != nil else {
            state.loadState = .idle
            return nil
        }
        state.loadState = .loading
        return state.requestGeneration
    }

    @discardableResult
    public static func applyListSuccess(
        state: inout StarterIssuesCardState,
        generation: UInt64,
        hostId: String,
        projectId: String,
        result: StarterIssuesListResult
    ) -> Bool {
        guard generation == state.requestGeneration,
              state.hostId == hostId,
              state.projectId == projectId else {
            return false
        }
        state.loadState = .loaded(result)
        state.lastBlockReason = nil
        if let selected = state.selectedIssueRef,
           !result.items.contains(where: { $0.number == selected.number && $0.repo.caseInsensitiveCompare(selected.repo) == .orderedSame }) {
            state.selectedIssueRef = nil
        }
        return true
    }

    @discardableResult
    public static func applyListFailure(
        state: inout StarterIssuesCardState,
        generation: UInt64,
        hostId: String,
        projectId: String,
        reason: StarterIssueSendBlockReason
    ) -> Bool {
        guard generation == state.requestGeneration,
              state.hostId == hostId,
              state.projectId == projectId else {
            return false
        }
        state.selectedIssueRef = nil
        if reason == .unsupported {
            state.loadState = .unsupported
        } else {
            state.loadState = .failed(reason)
        }
        state.lastBlockReason = reason
        return true
    }
}

public protocol StarterIssuesRepository: Sendable {
    func fetchStarterIssues(projectId: String, limit: Int) async throws -> StarterIssuesListResult
    func revalidateStarterIssue(
        projectId: String,
        number: Int,
        expectedRepo: String?,
        forSend: Bool
    ) async throws -> StarterIssueRevalidationResult
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
