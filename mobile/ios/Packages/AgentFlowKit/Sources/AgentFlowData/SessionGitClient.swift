import AgentFlowDomain
import Foundation

package struct SessionGitFile: Identifiable, Sendable, Equatable {
    package let path: String
    package let index: String
    package let workingTree: String
    package let originalPath: String?

    package init(path: String, index: String, workingTree: String, originalPath: String? = nil) {
        self.path = path
        self.index = index
        self.workingTree = workingTree
        self.originalPath = originalPath
    }

    package var id: String { "\(index)\(workingTree) \(path)" }

    package var isConflicted: Bool {
        index == "U" || workingTree == "U" || ["AA", "DD"].contains(index + workingTree)
    }

    package var isStaged: Bool {
        !isConflicted && !["", " ", "?", "!"].contains(index)
    }

    package var isPartlyStaged: Bool {
        isStaged && !["", " "].contains(workingTree)
    }
}

package struct SessionGitStatus: Sendable, Equatable {
    package let branch: String?
    package let baseBranch: String?
    package let ahead: Int
    package let behind: Int
    package let files: [SessionGitFile]
    package let truncated: Bool

    package init(
        branch: String?, baseBranch: String? = nil, ahead: Int = 0, behind: Int = 0,
        files: [SessionGitFile] = [], truncated: Bool = false
    ) {
        self.branch = branch
        self.baseBranch = baseBranch
        self.ahead = ahead
        self.behind = behind
        self.files = files
        self.truncated = truncated
    }

    package var pushableBranch: String? {
        SessionGitBranch.named(branch)
    }

    package var pushableBase: String? {
        SessionGitBranch.named(baseBranch)
    }
}

package enum SessionGitBranch {
    package static func named(_ raw: String?) -> String? {
        guard var name = raw?.trimmingCharacters(in: .whitespacesAndNewlines), !name.isEmpty else { return nil }
        for prefix in ["refs/heads/", "refs/remotes/origin/", "origin/"] where name.hasPrefix(prefix) {
            name.removeFirst(prefix.count)
            break
        }
        let isCommit = name.count == 40 && name.allSatisfy(\.isHexDigit)
        guard !name.isEmpty, !isCommit, name != "HEAD", !name.hasPrefix("-"),
              !name.contains(":"), !name.contains(where: \.isWhitespace) else { return nil }
        return name
    }
}

package enum SessionGitCommitScope: Sendable, Equatable {
    case paths([String])
    case stagedOnly

    package static func resolve(selected: [SessionGitFile]) -> SessionGitCommitScope {
        let paths = selected.filter { !$0.isStaged }.map(\.path)
        return paths.isEmpty ? .stagedOnly : .paths(paths)
    }
}

package enum SessionGitRepositoryRoot {
    static let marker = ".git"

    package static func isMissing(_ error: any Error) -> Bool {
        guard case DomainError.serverRefused(let code, let message) = error else { return false }
        return code == "git_commit_failed" && message.contains("pathspec '\(marker)' did not match any files")
    }
}

package struct SessionPullRequest: Sendable, Equatable {
    package struct Checks: Sendable, Equatable {
        package let state: String
        package let total: Int
        package let passed: Int
        package let failed: Int
        package let pending: Int

        package init(state: String, total: Int = 0, passed: Int = 0, failed: Int = 0, pending: Int = 0) {
            self.state = state
            self.total = total
            self.passed = passed
            self.failed = failed
            self.pending = pending
        }
    }

    package struct File: Identifiable, Sendable, Equatable {
        package let path: String
        package let additions: Int
        package let deletions: Int
        package var id: String { path }

        package init(path: String, additions: Int, deletions: Int) {
            self.path = path
            self.additions = additions
            self.deletions = deletions
        }
    }

    package let id: String
    package let number: Int
    package let title: String
    package let state: String
    package let headBranch: String
    package let baseBranch: String
    package let headSha: String
    package let checks: Checks
    package let reviewDecision: String
    package let approvals: Int
    package let mergeable: String
    package let linkedIssues: [Int]
    package let changedFiles: Int?
    package let files: [File]

    package init(
        id: String, number: Int, title: String, state: String, headBranch: String, baseBranch: String,
        headSha: String, checks: Checks, reviewDecision: String = "none", approvals: Int = 0,
        mergeable: String = "unknown", linkedIssues: [Int] = [], changedFiles: Int? = nil, files: [File] = []
    ) {
        self.id = id
        self.number = number
        self.title = title
        self.state = state
        self.headBranch = headBranch
        self.baseBranch = baseBranch
        self.headSha = headSha
        self.checks = checks
        self.reviewDecision = reviewDecision
        self.approvals = approvals
        self.mergeable = mergeable
        self.linkedIssues = linkedIssues
        self.changedFiles = changedFiles
        self.files = files
    }
}

package struct SessionPullRequestLink: Sendable, Equatable {
    package let connected: Bool
    package let connectionMessage: String?
    package let pullRequest: SessionPullRequest?

    package init(connected: Bool, connectionMessage: String? = nil, pullRequest: SessionPullRequest?) {
        self.connected = connected
        self.connectionMessage = connectionMessage
        self.pullRequest = pullRequest
    }
}

package protocol SessionGitService: Sendable {
    func status(sessionID: String) async throws -> SessionGitStatus
    func diff(sessionID: String) async throws -> [DiffFile]
    func commit(sessionID: String, message: String, scope: SessionGitCommitScope) async throws -> String
    func push(sessionID: String, refspec: String) async throws
    func syncPullRequests(projectID: String) async throws
    func pullRequest(sessionID: String) async throws -> SessionPullRequestLink
    func merge(pullRequestID: String, headSha: String) async throws -> Bool
}

struct SessionGitStatusDTO: Decodable, Sendable {
    struct FileDTO: Decodable, Sendable {
        let path: String
        let index: String?
        let workingTree: String?
        let origPath: String?
    }

    let branch: String?
    let baseBranch: String?
    let ahead: Int?
    let behind: Int?
    let files: [FileDTO]
    let truncated: Bool?

    func toStatus() -> SessionGitStatus {
        SessionGitStatus(
            branch: branch, baseBranch: baseBranch, ahead: ahead ?? 0, behind: behind ?? 0,
            files: files.map {
                SessionGitFile(
                    path: $0.path, index: $0.index ?? " ", workingTree: $0.workingTree ?? " ",
                    originalPath: $0.origPath
                )
            },
            truncated: truncated ?? false
        )
    }
}

struct SessionGitCommitBody: Encodable, Sendable {
    let message: String
    let paths: [String]?
    let stageAll: Bool

    init(message: String, scope: SessionGitCommitScope) {
        self.message = message
        switch scope {
        case .paths(let selected): paths = [SessionGitRepositoryRoot.marker] + selected
        case .stagedOnly: paths = nil
        }
        stageAll = false
    }
}

struct SessionGitPushBody: Encodable, Sendable {
    let branch: String
}

struct SessionGitCommitReceiptDTO: Decodable, Sendable {
    let ok: Bool?
    let sha: String?
}

struct SessionGitPushReceiptDTO: Decodable, Sendable {
    let ok: Bool?
}

struct SessionGithubSyncBody: Encodable, Sendable {}

struct SessionGithubSyncReceiptDTO: Decodable, Sendable {
    let ok: Bool?
}

struct SessionPullRequestMergeBody: Encodable, Sendable {
    let method: String
    let sha: String
}

struct SessionPullRequestMergeReceiptDTO: Decodable, Sendable {
    let merged: Bool?
}

struct SessionGithubDTO: Decodable, Sendable {
    struct ConnectionDTO: Decodable, Sendable {
        let connected: Bool?
        let message: String?
    }

    struct PullRequestRefDTO: Decodable, Sendable {
        let id: String
    }

    let connection: ConnectionDTO?
    let pr: PullRequestRefDTO?
}

struct SessionPullRequestDTO: Decodable, Sendable {
    struct ChecksDTO: Decodable, Sendable {
        let state: String?
        let total: Int?
        let passed: Int?
        let failed: Int?
        let pending: Int?
    }

    struct ReviewDTO: Decodable, Sendable {
        let author: String?
        let state: String?
    }

    struct FileDTO: Decodable, Sendable {
        let path: String
        let additions: Int?
        let deletions: Int?
    }

    let id: String
    let number: Int
    let title: String?
    let state: String?
    let headBranch: String?
    let baseBranch: String?
    let headSha: String?
    let checks: ChecksDTO?
    let reviewDecision: String?
    let reviews: [ReviewDTO]?
    let mergeable: String?
    let linkedIssues: [Int]?
    let changedFiles: Int?
    let files: [FileDTO]?

    func toPullRequest() -> SessionPullRequest {
        let rows = files ?? []
        var latest: [String: String] = [:]
        for review in reviews ?? [] {
            guard let author = review.author, let state = review.state?.lowercased(), state != "commented" else { continue }
            latest[author] = state
        }
        let reported = max(changedFiles ?? 0, rows.count)
        return SessionPullRequest(
            id: id, number: number, title: title ?? "", state: state?.lowercased() ?? "",
            headBranch: headBranch ?? "", baseBranch: baseBranch ?? "", headSha: headSha ?? "",
            checks: .init(
                state: checks?.state?.lowercased() ?? "none", total: checks?.total ?? 0,
                passed: checks?.passed ?? 0, failed: checks?.failed ?? 0, pending: checks?.pending ?? 0
            ),
            reviewDecision: reviewDecision?.lowercased() ?? "none",
            approvals: latest.values.filter { $0 == "approved" }.count,
            mergeable: mergeable?.lowercased() ?? "unknown",
            linkedIssues: linkedIssues ?? [],
            changedFiles: reported > 0 ? reported : nil,
            files: rows.map { .init(path: $0.path, additions: $0.additions ?? 0, deletions: $0.deletions ?? 0) }
        )
    }
}

package struct SessionGitClient: SessionGitService {
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let host: RemoteHostProfile

    private func execute<T: Sendable>(
        write: Bool = false,
        operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: write)
        return try await profiles.executeIsolated(context: context, operation: operation)
    }

    private func segment(_ id: String) throws -> String {
        guard let value = RemoteHostProfile.encodePathSegment(id) else {
            throw DomainError.invalidInput("대상을 확인하세요.")
        }
        return value
    }

    package func status(sessionID: String) async throws -> SessionGitStatus {
        try await execute { context in
            let dto: SessionGitStatusDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(try segment(sessionID))/git/status",
                bearerToken: context.token
            )
            return dto.toStatus()
        }
    }

    package func diff(sessionID: String) async throws -> [DiffFile] {
        try await execute { context in
            let dto: SessionDiffResponseDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(try segment(sessionID))/diff",
                body: SessionDiffScopeRequestDTO(kind: "uncommitted"),
                bearerToken: context.token
            )
            return DtoMapper.mapDiffFiles(dto)
        }
    }

    package func commit(sessionID: String, message: String, scope: SessionGitCommitScope) async throws -> String {
        try await execute(write: true) { context in
            let receipt: SessionGitCommitReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(try segment(sessionID))/git/commit",
                body: SessionGitCommitBody(message: message, scope: scope),
                bearerToken: context.token
            )
            guard receipt.ok == true else { throw Self.unconfirmed }
            return receipt.sha ?? ""
        }
    }

    package func push(sessionID: String, refspec: String) async throws {
        try await execute(write: true) { context in
            let receipt: SessionGitPushReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(try segment(sessionID))/git/push",
                body: SessionGitPushBody(branch: refspec),
                bearerToken: context.token
            )
            guard receipt.ok == true else { throw Self.unconfirmed }
        }
    }

    package func syncPullRequests(projectID: String) async throws {
        try await execute(write: true) { context in
            let receipt: SessionGithubSyncReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/projects/\(try segment(projectID))/github/sync",
                body: SessionGithubSyncBody(),
                bearerToken: context.token
            )
            guard receipt.ok == true else { throw Self.unconfirmed }
        }
    }

    package func pullRequest(sessionID: String) async throws -> SessionPullRequestLink {
        try await execute { context in
            let link: SessionGithubDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/sessions/\(try segment(sessionID))/github",
                bearerToken: context.token
            )
            let connected = link.connection?.connected == true
            guard let reference = link.pr else {
                return SessionPullRequestLink(
                    connected: connected, connectionMessage: link.connection?.message, pullRequest: nil
                )
            }
            let detail: SessionPullRequestDTO = try await api.get(
                baseURL: context.profile.baseURL,
                path: "/api/prs/\(try segment(reference.id))",
                bearerToken: context.token
            )
            return SessionPullRequestLink(
                connected: connected, connectionMessage: link.connection?.message,
                pullRequest: detail.toPullRequest()
            )
        }
    }

    package func merge(pullRequestID: String, headSha: String) async throws -> Bool {
        try await execute(write: true) { context in
            let receipt: SessionPullRequestMergeReceiptDTO = try await api.post(
                baseURL: context.profile.baseURL,
                path: "/api/prs/\(try segment(pullRequestID))/merge",
                body: SessionPullRequestMergeBody(method: "squash", sha: headSha),
                bearerToken: context.token
            )
            return receipt.merged == true
        }
    }

    private static let unconfirmed = DomainError.invalidInput("서버가 끝났다고 알려 주지 않았어요.")
}

extension WorkspaceClient {
    package func sessionGitClient() -> SessionGitClient {
        SessionGitClient(api: api, profiles: profiles, host: host)
    }
}
