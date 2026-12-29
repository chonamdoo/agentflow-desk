import Foundation

public struct SessionGitCommitRequest: Encodable, Sendable, Equatable {
    public let message: String
    public let stageAll: Bool
    public let paths: [String]?

    public init(message: String, stageAll: Bool = true, paths: [String]? = nil) {
        self.message = message
        self.stageAll = stageAll
        self.paths = paths
    }
}

public struct SessionGitCommitOutcome: Sendable, Equatable {
    public let ok: Bool
    public let sha: String
    public let message: String

    public init(ok: Bool, sha: String, message: String) {
        self.ok = ok
        self.sha = sha
        self.message = message
    }
}

public struct SessionGitPushRequest: Encodable, Sendable, Equatable {
    public let remote: String?
    public let branch: String?
    public let forceWithLease: Bool

    public init(remote: String? = "origin", branch: String? = nil, forceWithLease: Bool = false) {
        self.remote = remote
        self.branch = branch
        self.forceWithLease = forceWithLease
    }
}

public struct SessionGitPushOutcome: Sendable, Equatable {
    public let ok: Bool
    public let remote: String
    public let branch: String?

    public init(ok: Bool, remote: String, branch: String?) {
        self.ok = ok
        self.remote = remote
        self.branch = branch
    }
}

public struct GitHubPrSummary: Identifiable, Sendable, Equatable {
    public let projectId: String
    public let number: Int
    public let title: String
    public let state: String
    public let url: String?
    public let headBranch: String?
    public let baseBranch: String?
    public let headSha: String?
    public let mergeable: String?
    public let sessionId: String?

    public var id: String { "\(projectId)#\(number)" }

    public var isOpen: Bool {
        state.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() == "open"
    }

    public init(
        projectId: String,
        number: Int,
        title: String,
        state: String,
        url: String? = nil,
        headBranch: String? = nil,
        baseBranch: String? = nil,
        headSha: String? = nil,
        mergeable: String? = nil,
        sessionId: String? = nil
    ) {
        self.projectId = projectId
        self.number = number
        self.title = title
        self.state = state
        self.url = url
        self.headBranch = headBranch
        self.baseBranch = baseBranch
        self.headSha = headSha
        self.mergeable = mergeable
        self.sessionId = sessionId
    }
}

public struct SessionGitHubLinks: Sendable, Equatable {
    public let linkedPr: GitHubPrSummary?
    public let linkedIssue: SessionGitHubIssueSummary?

    public var linkedCount: Int {
        (linkedPr != nil ? 1 : 0) + (linkedIssue != nil ? 1 : 0)
    }

    public init(linkedPr: GitHubPrSummary?, linkedIssue: SessionGitHubIssueSummary? = nil) {
        self.linkedPr = linkedPr
        self.linkedIssue = linkedIssue
    }
}

public struct GitHubPrDiffFile: Identifiable, Sendable, Equatable {
    public let path: String
    public let status: String?
    public let additions: Int
    public let deletions: Int
    public let patch: String?

    public var id: String { path }

    public init(path: String, status: String? = nil, additions: Int = 0, deletions: Int = 0, patch: String? = nil) {
        self.path = path
        self.status = status
        self.additions = additions
        self.deletions = deletions
        self.patch = patch
    }
}

public struct GitHubPrDiff: Sendable, Equatable {
    public let headSha: String?
    public let changedFiles: Int
    public let files: [GitHubPrDiffFile]

    public init(headSha: String?, changedFiles: Int, files: [GitHubPrDiffFile]) {
        self.headSha = headSha
        self.changedFiles = changedFiles
        self.files = files
    }
}

public struct GitHubPrMergeOutcome: Sendable, Equatable {
    public let ok: Bool
    public let merged: Bool
    public let sha: String?

    public init(ok: Bool, merged: Bool, sha: String?) {
        self.ok = ok
        self.merged = merged
        self.sha = sha
    }
}

public enum SessionGitActionGate {
    public static func canMutate(scope: MobileScope?) -> Bool {
        scope == .standard
    }

    public static func commitRefusalKo(scope: MobileScope?, message: String) -> String? {
        if scope == .readonly {
            return "보기 전용 연결에서는 커밋·푸시·PR 작업을 할 수 없습니다."
        }
        if scope != .standard {
            return "권한을 확인한 뒤 커밋하세요."
        }
        if message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return "커밋 메시지를 입력하세요."
        }
        return nil
    }

    public static func pushRefusalKo(scope: MobileScope?, branch: String?) -> String? {
        if scope == .readonly {
            return "보기 전용 연결에서는 커밋·푸시·PR 작업을 할 수 없습니다."
        }
        if scope != .standard {
            return "권한을 확인한 뒤 푸시하세요."
        }
        if let branch, branch.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return "브랜치를 확인하세요."
        }
        return nil
    }

    public static func mergeRefusalKo(scope: MobileScope?, pr: GitHubPrSummary) -> String? {
        guard scope == .standard else {
            return scope == .readonly
                ? "보기 전용 연결에서는 PR을 병합할 수 없습니다."
                : "권한을 확인한 뒤 PR을 병합하세요."
        }
        guard pr.isOpen else {
            return "열려 있는 PR만 병합할 수 있습니다."
        }
        guard let sha = pr.headSha?.trimmingCharacters(in: .whitespacesAndNewlines), !sha.isEmpty else {
            return "PR의 최신 커밋 SHA를 확인할 수 없어 병합할 수 없습니다."
        }
        return nil
    }

    public static func errorMessageKo(for error: Error) -> String {
        switch error {
        case DomainError.serverRefused(let rawCode, let message):
            let code = rawCode.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
            switch code {
            case "mobile_readonly", "readonly_forbidden", "forbidden", "owner_required":
                return "보기 전용 연결에서는 Git 커밋·푸시·PR 작업을 할 수 없습니다."
            case "detached_head":
                return "브랜치가 분리된 상태(HEAD)입니다. 브랜치를 체크아웃한 뒤 푸시하세요."
            case "unregistered_remote":
                return "저장소에 등록된 원격(remote)으로만 푸시할 수 있습니다."
            case "worktree_retiring":
                return "작업 폴더를 정리하는 중이라 Git 작업을 진행할 수 없습니다."
            case "invalid_git_ref":
                return "원격 또는 브랜치 이름이 올바르지 않습니다."
            case "invalid_path":
                return "허용되지 않은 저장소 경로입니다."
            case "invalid_request":
                return "커밋 메시지나 요청 내용을 확인하세요."
            case "missing_head_sha":
                return "최신 커밋 SHA 정보가 없어 병합할 수 없습니다."
            case "head_sha_mismatch":
                return "PR의 최신 커밋이 변경되었습니다. 새로고침 후 다시 확인하세요."
            case "github_merge_conflict":
                return "충돌이 있거나 열려 있지 않은 PR이어서 병합할 수 없습니다."
            case "gh_unauthenticated":
                return "호스트의 GitHub 인증이 필요합니다."
            case "gh_not_found":
                return "호스트에 GitHub CLI(gh)가 설치되어 있지 않습니다."
            case "git_commit_failed":
                return message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ? "커밋에 실패했습니다. 변경 상태와 충돌 여부를 확인하세요."
                    : "커밋에 실패했습니다: \(message)"
            case "git_push_failed":
                return message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ? "푸시에 실패했습니다. 원격 상태와 권한을 확인하세요."
                    : "푸시에 실패했습니다: \(message)"
            default:
                let trimmed = message.trimmingCharacters(in: .whitespacesAndNewlines)
                return trimmed.isEmpty ? "Git 작업을 처리하지 못했습니다." : trimmed
            }
        case DomainError.unauthorized:
            return "연결 인증이 만료되었습니다. 다시 연결한 뒤 시도하세요."
        case DomainError.invalidInput(let message):
            return message
        default:
            return "Git 작업을 처리하지 못했습니다. 연결과 권한을 확인하세요."
        }
    }
}
