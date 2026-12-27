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
