import Foundation

public enum SessionPromoteTarget: String, Sendable, Equatable, Codable, CaseIterable {
    case note
    case prd
    case project
}

public struct SessionPromoteRequest: Sendable, Equatable, Encodable {
    public let target: SessionPromoteTarget
    public let title: String?
    public let filename: String?
    public let projectId: String?

    public init(
        target: SessionPromoteTarget,
        title: String? = nil,
        filename: String? = nil,
        projectId: String? = nil
    ) {
        self.target = target
        self.title = title?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.filename = filename?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.projectId = projectId?.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
    }
}

public struct SessionPromoteOutcome: Sendable, Equatable {
    public let target: SessionPromoteTarget
    public let fileName: String?
    public let path: String?
    public let markdown: String?
    public let action: String?
    public let projectId: String?
    public let projectPath: String?
    public let title: String?
    public let prdMarkdown: String?
    public let prdPath: String?

    public init(
        target: SessionPromoteTarget,
        fileName: String? = nil,
        path: String? = nil,
        markdown: String? = nil,
        action: String? = nil,
        projectId: String? = nil,
        projectPath: String? = nil,
        title: String? = nil,
        prdMarkdown: String? = nil,
        prdPath: String? = nil
    ) {
        self.target = target
        self.fileName = fileName
        self.path = path
        self.markdown = markdown
        self.action = action
        self.projectId = projectId
        self.projectPath = projectPath
        self.title = title
        self.prdMarkdown = prdMarkdown
        self.prdPath = prdPath
    }

    public var displayFileName: String? {
        fileName ?? title
    }

    public var displayPath: String? {
        path ?? prdPath
    }
}

public enum SessionPromoteGate {
    public static func canPromote(
        scope: MobileScope?,
        capabilities: PhaseBServerCapabilities?,
        isDisconnected: Bool,
        session: ProjectSessionSummary?
    ) -> Bool {
        blockReasonKo(
            scope: scope,
            capabilities: capabilities,
            isDisconnected: isDisconnected,
            session: session
        ) == nil
    }

    public static func blockReasonKo(
        scope: MobileScope?,
        capabilities: PhaseBServerCapabilities?,
        isDisconnected: Bool,
        session: ProjectSessionSummary?
    ) -> String? {
        if isDisconnected {
            return "서버 연결이 끊겨 메모를 저장할 수 없어요."
        }
        if scope == .readonly {
            return "보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요."
        }
        if scope != .standard {
            return "권한을 확인한 뒤 서버에 저장하세요."
        }
        if capabilities?.supportsPromote != true {
            return "현재 서버에서 메모 승격 기능을 지원하지 않아요."
        }
        guard let session else {
            return "노트나 PRD로 저장할 일반·아이디어·문서 대화가 없어요."
        }
        if session.isArchived {
            return "보관된 대화는 서버 노트로 저장할 수 없어요."
        }
        if !session.isEverydayMode {
            return "일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요."
        }
        return nil
    }

    public static func successMessageKo(for outcome: SessionPromoteOutcome) -> (title: String, detail: String?) {
        switch outcome.target {
        case .note:
            let label = outcome.fileName ?? "메모"
            return ("노트를 저장했어요: \(label)", outcome.path)
        case .prd:
            let label = outcome.fileName ?? "PRD"
            return ("PRD를 저장했어요: \(label)", outcome.path)
        case .project:
            let label = outcome.title ?? "초안"
            return ("프로젝트 PRD 초안을 만들었어요: \(label)", outcome.prdPath)
        }
    }

    public static func errorMessageKo(for error: Error) -> String {
        switch error {
        case DomainError.actionForbiddenOnMobile:
            return "보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요."
        case DomainError.serverRefused(let rawCode, let message):
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            switch code {
            case "mobile_readonly", "readonly_forbidden", "mobile_scope_denied", "forbidden", "owner_required":
                return trimmed.isEmpty ? "보기 전용 연결에서는 생각 메모를 서버에 저장할 수 없어요." : trimmed
            case "af_session_unsupported":
                return trimmed.isEmpty ? "실행 관리 대화는 노트로 저장할 수 없어요." : trimmed
            case "invalid_session_mode":
                return trimmed.isEmpty ? "일반·아이디어·문서 대화만 서버 노트나 PRD로 저장할 수 있어요." : trimmed
            case "file_already_exists":
                return trimmed.isEmpty ? "같은 이름의 파일이 이미 있어요." : trimmed
            case "project_archived":
                return trimmed.isEmpty ? "보관된 프로젝트에는 저장할 수 없어요." : trimmed
            default:
                return trimmed.isEmpty ? "서버에 저장하지 못했어요." : trimmed
            }
        case DomainError.transportFailure:
            return "서버 연결이 끊겨 저장 결과를 확인하지 못했어요."
        case DomainError.unauthorized:
            return "연결 인증이 만료되었어요. 다시 연결한 뒤 시도해 주세요."
        case DomainError.noActiveProfile:
            return "연결된 서버가 없어요."
        case DomainError.invalidInput(let message):
            return message
        default:
            return "서버에 저장하지 못했어요."
        }
    }
}

public struct SessionCheckpoint: Identifiable, Sendable, Equatable, Hashable {
    public let sessionId: String
    public let index: Int
    public let ref: String
    public let commit: String
    public let turnId: String?
    public let createdAt: String?

    public var id: String { "\(sessionId)#\(index)" }

    public init(
        sessionId: String,
        index: Int,
        ref: String,
        commit: String,
        turnId: String? = nil,
        createdAt: String? = nil
    ) {
        self.sessionId = sessionId
        self.index = index
        self.ref = ref
        self.commit = commit
        self.turnId = turnId
        self.createdAt = createdAt
    }

    public var shortCommit: String {
        String(commit.prefix(7))
    }
}

public struct SessionRestoreRequest: Sendable, Equatable {
    public let turnId: String?
    public let index: Int?
    public let paths: [String]

    public init(turnId: String, paths: [String] = []) {
        self.turnId = turnId.trimmingCharacters(in: .whitespacesAndNewlines).nilIfEmpty
        self.index = nil
        self.paths = paths.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
    }

    public init(index: Int, paths: [String] = []) {
        self.turnId = nil
        self.index = index >= 0 ? index : nil
        self.paths = paths.map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }.filter { !$0.isEmpty }
    }

    public var isValid: Bool {
        (turnId != nil) != (index != nil)
    }
}

public struct SessionRestoreOutcome: Sendable, Equatable {
    public let index: Int
    public let restored: [String]
    public let deleted: [String]
    public let lessonCaptureFailed: Bool

    public init(
        index: Int,
        restored: [String],
        deleted: [String],
        lessonCaptureFailed: Bool = false
    ) {
        self.index = index
        self.restored = restored
        self.deleted = deleted
        self.lessonCaptureFailed = lessonCaptureFailed
    }

    public var changedCount: Int {
        restored.count + deleted.count
    }
}

public enum SessionRestoreGate {
    public static func canMutate(scope: MobileScope?) -> Bool {
        scope == .standard
    }

    public static func blockReasonKo(
        scope: MobileScope?,
        capabilities: PhaseBServerCapabilities?,
        isDisconnected: Bool,
        session: ProjectSessionSummary?
    ) -> String? {
        if isDisconnected {
            return "서버 연결이 끊겨 파일을 되돌릴 수 없어요."
        }
        if scope == .readonly {
            return "보기 전용 연결에서는 파일을 되돌릴 수 없어요."
        }
        if scope != .standard {
            return "권한을 확인한 뒤 파일을 되돌리세요."
        }
        if capabilities?.supportsCheckpoints != true {
            return "현재 서버에서 체크포인트 복원을 지원하지 않아요."
        }
        guard let session else {
            return "확인할 대화를 선택하세요."
        }
        if session.isArchived {
            return "보관된 대화에서는 파일을 되돌릴 수 없어요."
        }
        if session.isActiveTurn || session.status.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "waiting" {
            return "답변이 진행 중이에요. 멈추거나 끝난 뒤에 되돌리세요."
        }
        if session.autonomy?.effective == "read_only" || session.autonomy?.requested == "read_only" {
            return "읽기 전용 대화에서는 파일을 되돌릴 수 없어요."
        }
        return nil
    }

    public static func successMessageKo(for outcome: SessionRestoreOutcome) -> String {
        let count = outcome.changedCount
        let base: String
        switch count {
        case 0:
            base = "되돌릴 파일이 없어요"
        case 1:
            base = "파일 1개를 되돌렸어요"
        default:
            base = "파일 \(count)개를 되돌렸어요"
        }
        if outcome.lessonCaptureFailed {
            return "\(base) (기록 저장은 실패했어요)"
        }
        return base
    }

    public static func errorMessageKo(for error: Error) -> String {
        switch error {
        case DomainError.actionForbiddenOnMobile:
            return "보기 전용 연결에서는 파일을 되돌릴 수 없어요."
        case DomainError.serverRefused(let rawCode, let message):
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
            switch code {
            case "mobile_readonly", "readonly_forbidden", "forbidden", "owner_required":
                return trimmed.isEmpty ? "보기 전용 연결에서는 파일을 되돌릴 수 없어요." : trimmed
            case "session_read_only":
                return trimmed.isEmpty ? "읽기 전용 대화에서는 파일을 되돌릴 수 없어요." : trimmed
            case "session_archived":
                return trimmed.isEmpty ? "보관된 대화에서는 파일을 되돌릴 수 없어요." : trimmed
            case "turn_running":
                return trimmed.isEmpty ? "답변이 진행 중이에요. 멈추거나 끝난 뒤에 되돌리세요." : trimmed
            case "af_session_unsupported":
                return trimmed.isEmpty ? "실행 관리 대화는 직접 되돌릴 수 없어요." : trimmed
            case "everyday_session_no_git", "not_a_git_repo":
                return trimmed.isEmpty ? "Git 저장소가 없는 대화라 파일을 되돌릴 수 없어요." : trimmed
            case "worktree_removed":
                return trimmed.isEmpty ? "작업 폴더가 삭제되어 되돌릴 수 없어요." : trimmed
            case "checkpoint_not_found":
                return trimmed.isEmpty ? "선택한 체크포인트를 찾지 못했어요." : trimmed
            case "no_baseline":
                return trimmed.isEmpty ? "이 답변 이전의 기준 시점이 없어요." : trimmed
            case "invalid_path", "invalid_request":
                return trimmed.isEmpty ? "되돌릴 경로 또는 요청을 확인하세요." : trimmed
            case "restore_failed":
                return trimmed.isEmpty ? "되돌리기 실패" : "되돌리기 실패: \(trimmed)"
            default:
                return trimmed.isEmpty ? "되돌리기 실패" : "되돌리기 실패: \(trimmed)"
            }
        case DomainError.transportFailure:
            return "서버 연결이 끊겨 되돌리기 결과를 확인하지 못했어요."
        case DomainError.unauthorized:
            return "연결 인증이 만료되었어요. 다시 연결한 뒤 시도해 주세요."
        case DomainError.noActiveProfile:
            return "연결된 서버가 없어요."
        case DomainError.invalidInput(let message):
            return message
        default:
            return "되돌리기 실패"
        }
    }
}

private extension String {
    var nilIfEmpty: String? {
        isEmpty ? nil : self
    }
}
