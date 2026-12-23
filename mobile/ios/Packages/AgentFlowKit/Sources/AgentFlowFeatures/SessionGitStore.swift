import AgentFlowData
import AgentFlowDomain
import Foundation
import Observation

struct SessionGitNotice: Equatable {
    let title: String
    let detail: String

    init(title: String, detail: String) {
        self.title = title
        self.detail = detail
    }

    init(_ error: Error, sending: Bool = false) {
        guard let failure = error as? DomainError else {
            title = sending ? "결과를 확인하지 못했어요" : "불러오지 못했어요"
            detail = sending ? Self.uncertain(error.localizedDescription) : error.localizedDescription
            return
        }
        switch failure {
        case .serverRefused(let code, let message):
            title = Self.title(for: code)
            let vanished = code == "git_commit_failed" && message.contains("did not match any files")
            if SessionGitRepositoryRoot.isMissing(failure) {
                detail = Self.subfolder
            } else {
                detail = vanished ? "\(Self.pathsNotFound)\n\(message) (\(code))" : "\(message) (\(code))"
            }
        case .transportFailure(let kind, let message):
            let reached = sending && !kind.requestNeverLeftDevice
            title = reached ? "결과를 확인하지 못했어요" : "서버에 닿지 못했어요"
            detail = reached ? Self.uncertain(message) : message
        case .networkFailure(let message):
            title = sending ? "결과를 확인하지 못했어요" : "불러오지 못했어요"
            detail = sending ? Self.uncertain(message) : message
        case .invalidInput(let message):
            title = sending ? "결과를 확인하지 못했어요" : "불러오지 못했어요"
            detail = message
        case .unauthorized:
            title = "다시 로그인해야 해요"
            detail = failure.errorDescription ?? ""
        default:
            title = "연결을 확인하세요"
            detail = failure.errorDescription ?? ""
        }
    }

    private static let subfolder =
        "저장소의 하위 폴더에서 시작한 대화라 고른 파일을 정확히 가리킬 수 없어요. 아무것도 커밋하지 않았어요. 컴퓨터에서 커밋하세요."
    private static let pathsNotFound = "고른 파일을 찾지 못했어요. 새로 읽은 목록을 보고 다시 고르세요."

    private static func uncertain(_ message: String) -> String {
        "\(message) 서버에서 이미 끝났을 수 있어요. 새로 읽은 상태를 보고 다시 누르세요."
    }

    private static func title(for code: String) -> String {
        switch code {
        case "mobile_readonly", "forbidden": "이 연결에는 쓰기 권한이 없어요"
        case "project_forbidden": "이 연결에서 쓸 수 없는 프로젝트예요"
        case "git_commit_failed": "커밋하지 못했어요"
        case "git_push_failed": "푸시하지 못했어요"
        case "unregistered_remote": "저장소에 등록되지 않은 원격이에요"
        case "detached_head": "브랜치를 고르지 않은 상태예요"
        case "worktree_retiring": "정리 중인 작업 폴더예요"
        case "workspace_lease_timeout": "다른 작업이 이 폴더를 쓰고 있어요"
        case "not_a_repo": "Git 저장소가 아니에요"
        case "workdir_not_found": "작업 폴더를 찾지 못했어요"
        case "github_merge_conflict": "병합하지 못했어요"
        case "head_sha_mismatch": "그사이 PR에 새 커밋이 올라왔어요"
        case "github_repo_not_configured": "GitHub 저장소가 연결되지 않았어요"
        case "gh_not_found", "gh_unauthenticated": "컴퓨터의 GitHub 연결을 확인하세요"
        case "github_not_found", "not_found": "대상을 찾지 못했어요"
        default: "서버가 요청을 거절했어요"
        }
    }
}

enum SessionGitPushTarget: Equatable {
    case work
    case base
}

@MainActor @Observable
final class SessionGitStore {
    enum Action: Equatable {
        case commit
        case push(SessionGitPushTarget)
        case merge
    }

    struct Commit: Equatable {
        let sha: String
        let fileCount: Int
    }

    private(set) var status: SessionGitStatus?
    private(set) var statusNotice: SessionGitNotice?
    private(set) var statusIsFresh = false
    private(set) var diff: [DiffFile]?
    private(set) var diffNotice: SessionGitNotice?
    private(set) var link: SessionPullRequestLink?
    private(set) var linkNotice: SessionGitNotice?
    private(set) var linkIsFresh = false
    private(set) var syncNotice: SessionGitNotice?
    private(set) var startsInSubfolder = false
    private(set) var running: Action?
    private(set) var lastCommit: Commit?
    private(set) var lastPush: String?
    private(set) var lastMerge: String?
    private(set) var gitNotice: SessionGitNotice?
    private(set) var mergeNotice: SessionGitNotice?
    private(set) var needsSignIn = false
    var message = ""

    private var deselected: Set<String> = []
    private var knownConflicts: Set<String> = []
    private var service: (any SessionGitService)?
    private var sessionID = ""
    private var generation = 0

    func attach(_ service: (any SessionGitService)?, sessionID: String) {
        if self.sessionID != sessionID { startsInSubfolder = false }
        self.service = service
        self.sessionID = sessionID
    }

    var isAttached: Bool { service != nil }

    var selectedFiles: [SessionGitFile] {
        status?.files.filter { isSelected($0) } ?? []
    }

    func isSelected(_ file: SessionGitFile) -> Bool {
        file.isStaged || !deselected.contains(file.id)
    }

    func toggle(_ file: SessionGitFile) {
        guard running == nil, !file.isStaged else { return }
        if deselected.remove(file.id) == nil { deselected.insert(file.id) }
    }

    func counts(for file: SessionGitFile) -> DiffFile? {
        diff?.first { $0.path == file.path }
    }

    var baseBranch: String? {
        status?.pushableBase ?? SessionGitBranch.named(link?.pullRequest?.baseBranch)
    }

    func commitBlocker(access: String?) -> String? {
        if let blocker = commonBlocker(access: access, fresh: statusIsFresh, notice: statusNotice) { return blocker }
        guard let status, !status.files.isEmpty else { return "커밋할 변경이 없어요." }
        if selectedFiles.isEmpty { return "커밋할 파일을 고르세요." }
        if startsInSubfolder, SessionGitCommitScope.resolve(selected: selectedFiles) != .stagedOnly {
            return "하위 폴더에서 시작한 대화라 이미 담긴 파일만 커밋할 수 있어요."
        }
        if message.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "무엇을 바꿨는지 적으세요." }
        return nil
    }

    func pushBlocker(_ target: SessionGitPushTarget, access: String?) -> String? {
        if let blocker = commonBlocker(access: access, fresh: statusIsFresh, notice: statusNotice) { return blocker }
        guard status?.pushableBranch != nil else { return "지금 브랜치를 알 수 없어 푸시할 수 없어요." }
        if target == .base, baseBranch == nil { return "기본 브랜치 이름을 서버가 알려 주지 않아 바로 푸시할 수 없어요." }
        return nil
    }

    func mergeBlocker(access: String?) -> String? {
        if let pullRequest = link?.pullRequest, let reason = Self.stateBlocker(pullRequest) { return reason }
        if let blocker = commonBlocker(access: access, fresh: linkIsFresh, notice: linkNotice) { return blocker }
        guard let link else { return "연결된 PR이 없어요." }
        return Self.readinessBlocker(link)
    }

    private static func stateBlocker(_ pullRequest: SessionPullRequest) -> String? {
        switch pullRequest.state {
        case "open": nil
        case "merged": "이미 병합된 PR이에요."
        case "closed": "닫힌 PR이라 병합할 수 없어요."
        case "draft": "초안 PR이라 병합할 수 없어요."
        default: "PR 상태를 확인하지 못해 병합할 수 없어요."
        }
    }

    private static func readinessBlocker(_ link: SessionPullRequestLink) -> String? {
        guard let pullRequest = link.pullRequest else { return "연결된 PR이 없어요." }
        guard link.connected else { return link.connectionMessage ?? "컴퓨터의 GitHub 연결을 확인하세요." }
        if pullRequest.mergeable == "conflicting" { return "\(pullRequest.baseBranch) 브랜치와 충돌해요. 충돌을 풀어야 병합할 수 있어요." }
        if pullRequest.checks.state == "failure" { return "실패한 검사가 있어 병합할 수 없어요." }
        if pullRequest.checks.state == "pending" { return "검사가 끝나야 병합할 수 있어요." }
        if pullRequest.headSha.isEmpty { return "PR의 마지막 커밋을 확인하지 못해 병합할 수 없어요." }
        return nil
    }

    private func commonBlocker(access: String?, fresh: Bool, notice: SessionGitNotice?) -> String? {
        if let access { return access }
        if running != nil { return "처리하고 있어요." }
        if let notice { return "\(notice.title). 새로고침하세요." }
        return fresh ? nil : "상태를 읽고 있어요."
    }

    func reload(syncing projectID: String? = nil) async {
        guard let service, running == nil else { return }
        generation += 1
        let current = generation
        let id = sessionID
        statusIsFresh = false
        linkIsFresh = false
        statusNotice = nil
        linkNotice = nil
        if projectID != nil { syncNotice = nil }
        async let nextStatus = Self.capture { try await service.status(sessionID: id) }
        async let nextDiff = Self.capture { try await service.diff(sessionID: id) }
        async let nextLink = Self.readLink(service, sessionID: id, syncing: projectID)
        let statusResult = await nextStatus
        guard isCurrent(current) else { return }
        switch statusResult {
        case .success(let value): apply(value)
        case .failure(let error): statusNotice = notice(for: error)
        }
        let diffResult = await nextDiff
        guard isCurrent(current) else { return }
        switch diffResult {
        case .success(let value):
            diff = value
            diffNotice = nil
        case .failure(let error):
            diff = nil
            diffNotice = notice(for: error)
        }
        let linkResult = await nextLink
        guard isCurrent(current) else { return }
        if let refusal = linkResult.refusal { syncNotice = notice(for: refusal) }
        switch linkResult.link {
        case .success(let value): apply(value)
        case .failure(let error): linkNotice = notice(for: error)
        }
    }

    func commit(access: String?) async {
        guard commitBlocker(access: access) == nil, let service, let shown = status else { return }
        begin(.commit)
        lastCommit = nil
        lastPush = nil
        defer { finish() }
        do {
            let latest = try await service.status(sessionID: sessionID)
            guard latest.files == shown.files, latest.branch == shown.branch, latest.truncated == shown.truncated else {
                gitNotice = Self.changed
                return
            }
        } catch {
            gitNotice = notice(for: error)
            return
        }
        let selected = selectedFiles
        do {
            let sha = try await service.commit(
                sessionID: sessionID,
                message: message.trimmingCharacters(in: .whitespacesAndNewlines),
                scope: .resolve(selected: selected)
            )
            lastCommit = Commit(sha: sha, fileCount: selected.count)
            message = ""
        } catch {
            if SessionGitRepositoryRoot.isMissing(error) { startsInSubfolder = true }
            gitNotice = notice(for: error, sending: true)
        }
    }

    func push(_ target: SessionGitPushTarget, access: String?) async {
        guard pushBlocker(target, access: access) == nil, let service, let shown = status,
              let branch = shown.pushableBranch else { return }
        let destination = target == .base ? baseBranch ?? branch : branch
        begin(.push(target))
        lastPush = nil
        defer { finish() }
        do {
            let latest = try await service.status(sessionID: sessionID)
            guard latest.branch == shown.branch, latest.ahead == shown.ahead else {
                gitNotice = Self.changed
                return
            }
        } catch {
            gitNotice = notice(for: error)
            return
        }
        do {
            let refspec = destination == branch ? branch : "refs/heads/\(branch):refs/heads/\(destination)"
            try await service.push(sessionID: sessionID, refspec: refspec)
            lastPush = destination
        } catch {
            gitNotice = notice(for: error, sending: true)
        }
    }

    func merge(access: String?) async {
        guard mergeBlocker(access: access) == nil, let service, let shown = link?.pullRequest else { return }
        begin(.merge)
        lastMerge = nil
        defer { finish() }
        do {
            let latest = try await service.pullRequest(sessionID: sessionID)
            guard let fresh = latest.pullRequest, fresh.id == shown.id, fresh.headSha == shown.headSha,
                  fresh.baseBranch == shown.baseBranch, fresh.state == shown.state else {
                mergeNotice = Self.changed
                return
            }
            link = latest
            if let reason = Self.readinessBlocker(latest) {
                mergeNotice = SessionGitNotice(title: "병합하지 않았어요", detail: reason)
                return
            }
        } catch {
            mergeNotice = notice(for: error)
            return
        }
        do {
            if try await service.merge(pullRequestID: shown.id, headSha: shown.headSha) {
                lastMerge = shown.baseBranch
            } else {
                mergeNotice = SessionGitNotice(
                    title: "아직 병합되지 않았어요", detail: "GitHub이 병합을 끝냈다고 알려 주지 않았어요."
                )
            }
        } catch {
            mergeNotice = notice(for: error, sending: true)
        }
    }

    private static let changed = SessionGitNotice(
        title: "그사이 내용이 바뀌어 보내지 않았어요", detail: "새로 읽은 내용을 확인하고 다시 누르세요."
    )

    private func begin(_ action: Action) {
        generation += 1
        running = action
        gitNotice = nil
        mergeNotice = nil
    }

    private func finish() {
        running = nil
        statusIsFresh = false
        linkIsFresh = false
    }

    private func isCurrent(_ expected: Int) -> Bool {
        expected == generation && !Task.isCancelled
    }

    private func apply(_ value: SessionGitStatus) {
        let conflicts = Set(value.files.filter(\.isConflicted).map(\.id))
        deselected.formUnion(conflicts.subtracting(knownConflicts))
        deselected.formIntersection(value.files.map(\.id))
        knownConflicts = conflicts
        status = value
        statusIsFresh = true
    }

    private func apply(_ value: SessionPullRequestLink) {
        link = value
        linkIsFresh = true
    }

    private func notice(for error: Error, sending: Bool = false) -> SessionGitNotice {
        if case DomainError.unauthorized = error { needsSignIn = true }
        return SessionGitNotice(error, sending: sending)
    }

    private struct LinkRead: Sendable {
        let refusal: (any Error)?
        let link: Result<SessionPullRequestLink, any Error>
    }

    private nonisolated static func readLink(
        _ service: any SessionGitService, sessionID: String, syncing projectID: String?
    ) async -> LinkRead {
        var refusal: (any Error)?
        if let projectID {
            do {
                try await service.syncPullRequests(projectID: projectID)
            } catch {
                refusal = error
            }
        }
        let link = await capture { try await service.pullRequest(sessionID: sessionID) }
        return LinkRead(refusal: refusal, link: link)
    }

    private nonisolated static func capture<Value: Sendable>(
        _ operation: @Sendable () async throws -> Value
    ) async -> Result<Value, any Error> {
        do {
            return .success(try await operation())
        } catch {
            return .failure(error)
        }
    }
}
