import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import SwiftUI
import XCTest

#if canImport(AppKit)
import AppKit
#endif

private actor FakeSessionGitService: SessionGitService {
    var statuses: [SessionGitStatus]
    var links: [SessionPullRequestLink]
    var diffError: DomainError?
    var commitError: DomainError?
    var pushError: DomainError?
    var merged = true
    private(set) var commits: [SessionGitCommitScope] = []
    private(set) var messages: [String] = []
    private(set) var pushes: [String] = []
    private(set) var merges: [String] = []
    private var gates: [CheckedContinuation<Void, Never>] = []
    private var holdsCommit = false

    init(
        statuses: [SessionGitStatus], links: [SessionPullRequestLink],
        diffError: DomainError? = nil, commitError: DomainError? = nil, pushError: DomainError? = nil, merged: Bool = true
    ) {
        self.statuses = statuses
        self.links = links
        self.diffError = diffError
        self.commitError = commitError
        self.pushError = pushError
        self.merged = merged
    }

    func holdCommit() { holdsCommit = true }

    func releaseCommit() {
        holdsCommit = false
        for gate in gates { gate.resume() }
        gates = []
    }

    var isHolding: Bool { !gates.isEmpty }

    func status(sessionID: String) async throws -> SessionGitStatus {
        statuses.count > 1 ? statuses.removeFirst() : statuses[0]
    }

    func diff(sessionID: String) async throws -> [DiffFile] {
        if let diffError { throw diffError }
        return [
            DiffFile(path: "src/apply/very/long/folder/name/that/must/wrap/on/small/phones/form.tsx", additions: 3, deletions: 1, lines: [
                DiffHunkLine(id: "1", oldLine: 1, newLine: nil, kind: .deletion, text: "old"),
                DiffHunkLine(id: "2", oldLine: nil, newLine: 1, kind: .addition, text: String(repeating: "new ", count: 80))
            ]),
            DiffFile(path: "b.ts", additions: 1, deletions: 0, lines: [])
        ]
    }

    func commit(sessionID: String, message: String, scope: SessionGitCommitScope) async throws -> String {
        if holdsCommit { await withCheckedContinuation { gates.append($0) } }
        commits.append(scope)
        messages.append(message)
        if let commitError { throw commitError }
        return "0123456789abcdef"
    }

    func push(sessionID: String, refspec: String) async throws {
        pushes.append(refspec)
        if let pushError { throw pushError }
    }

    func pullRequest(sessionID: String) async throws -> SessionPullRequestLink {
        links.count > 1 ? links.removeFirst() : links[0]
    }

    func merge(pullRequestID: String, headSha: String) async throws -> Bool {
        merges.append("\(pullRequestID)@\(headSha)")
        return merged
    }
}

@MainActor
final class SessionGitPanelTests: XCTestCase {
    private let edited = SessionGitFile(
        path: "src/apply/very/long/folder/name/that/must/wrap/on/small/phones/form.tsx", index: " ", workingTree: "M"
    )
    private let added = SessionGitFile(path: "b.ts", index: "?", workingTree: "?")
    private let staged = SessionGitFile(path: "c.ts", index: "M", workingTree: " ")
    private let conflicted = SessionGitFile(path: "d.ts", index: "U", workingTree: "U")

    private func pullRequest(
        state: String = "open", sha: String = "abc1234", checks: String = "success",
        mergeable: String = "mergeable", base: String = "main"
    ) -> SessionPullRequest {
        SessionPullRequest(
            id: "p1:42", number: 42, title: "신청 화면에 모집 기간과 남은 자리 표시", state: state,
            headBranch: "feat/apply-window", baseBranch: base, headSha: sha,
            checks: .init(state: checks, total: 4, passed: 4), reviewDecision: "approved", approvals: 2,
            mergeable: mergeable, linkedIssues: [38], changedFiles: 1,
            files: [.init(path: "b.ts", additions: 1, deletions: 0)]
        )
    }

    private func link(_ pullRequest: SessionPullRequest?, connected: Bool = true) -> SessionPullRequestLink {
        SessionPullRequestLink(connected: connected, pullRequest: pullRequest)
    }

    private func loaded(_ service: FakeSessionGitService) async -> SessionGitStore {
        let store = SessionGitStore()
        store.attach(service, sessionID: "s1")
        await store.reload()
        return store
    }

    func testCommitSendsOnlyChosenFilesThenWaitsForFreshStatus() async {
        let status = SessionGitStatus(branch: "feat/apply-window", files: [edited, added, staged])
        let service = FakeSessionGitService(statuses: [status], links: [link(nil)])
        let store = await loaded(service)
        XCTAssertEqual(store.commitBlocker(access: nil), "무엇을 바꿨는지 적으세요.")
        store.toggle(added)
        store.toggle(staged)
        XCTAssertEqual(store.selectedFiles, [edited, staged])
        store.message = "  마감일 표시 "
        await store.commit(access: nil)
        let commits = await service.commits
        let messages = await service.messages
        XCTAssertEqual(commits, [.paths([edited.path])])
        XCTAssertEqual(messages, ["마감일 표시"])
        XCTAssertEqual(store.lastCommit, SessionGitStore.Commit(sha: "0123456789abcdef", fileCount: 2))
        XCTAssertEqual(store.message, "")
        XCTAssertEqual(store.pushBlocker(.work, access: nil), "상태를 읽고 있어요.")
        await store.reload()
        XCTAssertNil(store.pushBlocker(.work, access: nil))
    }

    func testSecondPressWhileCommittingSendsNothing() async {
        let status = SessionGitStatus(branch: "feat/a", files: [edited])
        let service = FakeSessionGitService(statuses: [status], links: [link(pullRequest())])
        await service.holdCommit()
        let store = await loaded(service)
        store.message = "고침"
        let first = Task { await store.commit(access: nil) }
        for _ in 0..<500 {
            if await service.isHolding { break }
            try? await Task.sleep(for: .milliseconds(10))
        }
        let holding = await service.isHolding
        XCTAssertTrue(holding)
        await store.commit(access: nil)
        await store.push(.work, access: nil)
        await store.merge(access: nil)
        await service.releaseCommit()
        await first.value
        await store.commit(access: nil)
        let commits = await service.commits
        let pushes = await service.pushes
        let merges = await service.merges
        XCTAssertEqual(commits.count, 1)
        XCTAssertTrue(pushes.isEmpty)
        XCTAssertTrue(merges.isEmpty)
    }

    func testChangedFilesStopTheCommitAndKeepTheMessage() async {
        let service = FakeSessionGitService(
            statuses: [
                SessionGitStatus(branch: "feat/a", files: [edited]),
                SessionGitStatus(branch: "feat/a", files: [edited, added])
            ],
            links: [link(nil)]
        )
        let store = await loaded(service)
        store.message = "고침"
        await store.commit(access: nil)
        let commits = await service.commits
        XCTAssertTrue(commits.isEmpty)
        XCTAssertEqual(store.gitNotice?.title, "그사이 내용이 바뀌어 보내지 않았어요")
        XCTAssertEqual(store.message, "고침")
    }

    func testConflictsStartUnselectedAndKeepTheChoiceAfterReload() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", files: [edited, conflicted])], links: [link(nil)]
        )
        let store = await loaded(service)
        XCTAssertEqual(store.selectedFiles, [edited])
        store.toggle(conflicted)
        await store.reload()
        XCTAssertEqual(store.selectedFiles, [edited, conflicted])
    }

    func testPushTargetsWorkBranchAndNamedBase() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", ahead: 1)], links: [link(pullRequest(base: "trunk"))]
        )
        let store = await loaded(service)
        await store.push(.work, access: nil)
        XCTAssertEqual(store.lastPush, "feat/a")
        await store.reload()
        await store.push(.base, access: nil)
        XCTAssertEqual(store.lastPush, "trunk")
        let pushes = await service.pushes
        XCTAssertEqual(pushes, ["feat/a", "refs/heads/feat/a:refs/heads/trunk"])
    }

    func testUnknownBaseAndDetachedHeadBlockPushWithReason() async {
        let unknown = await loaded(FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a")], links: [link(nil)]
        ))
        XCTAssertNil(unknown.pushBlocker(.work, access: nil))
        XCTAssertEqual(unknown.pushBlocker(.base, access: nil), "기본 브랜치 이름을 서버가 알려 주지 않아 바로 푸시할 수 없어요.")
        let detached = await loaded(FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "HEAD (no branch)")], links: [link(nil)]
        ))
        XCTAssertEqual(detached.pushBlocker(.work, access: nil), "지금 브랜치를 알 수 없어 푸시할 수 없어요.")
    }

    func testPushRefusalShowsServerReasonAndCode() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a")], links: [link(nil)],
            pushError: .serverRefused(code: "git_push_failed", message: "! [rejected] non-fast-forward")
        )
        let store = await loaded(service)
        await store.push(.work, access: nil)
        XCTAssertNil(store.lastPush)
        XCTAssertEqual(store.gitNotice, SessionGitNotice(title: "푸시하지 못했어요", detail: "! [rejected] non-fast-forward (git_push_failed)"))
    }

    func testPartialCommitThatGitCannotFindSaysToChooseEveryFile() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", files: [edited, added])], links: [link(nil)],
            commitError: .serverRefused(
                code: "git_commit_failed", message: "fatal: pathspec 'packages/sub/a.ts' did not match any files"
            )
        )
        let store = await loaded(service)
        store.toggle(added)
        store.message = "고침"
        await store.commit(access: nil)
        XCTAssertNil(store.lastCommit)
        XCTAssertEqual(store.message, "고침")
        XCTAssertEqual(store.gitNotice?.title, "커밋하지 못했어요")
        XCTAssertEqual(store.gitNotice?.detail.contains("파일을 모두 골라야 커밋할 수 있어요."), true)
        XCTAssertEqual(store.gitNotice?.detail.contains("did not match any files"), true)
    }

    func testTimeoutSaysTheServerMayHaveFinished() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", files: [edited])], links: [link(nil)],
            commitError: .transportFailure(.timedOut, "시간이 지났어요.")
        )
        let store = await loaded(service)
        store.message = "고침"
        await store.commit(access: nil)
        XCTAssertEqual(store.gitNotice?.title, "결과를 확인하지 못했어요")
        XCTAssertEqual(store.gitNotice?.detail.contains("이미 끝났을 수 있어요"), true)
        XCTAssertNotNil(store.commitBlocker(access: nil))
    }

    func testMergeRunsOnceAndOnlyForTheShownCommit() async {
        let status = SessionGitStatus(branch: "feat/a")
        let service = FakeSessionGitService(statuses: [status], links: [link(pullRequest())])
        let store = await loaded(service)
        await store.merge(access: nil)
        await store.merge(access: nil)
        let merges = await service.merges
        XCTAssertEqual(merges, ["p1:42@abc1234"])
        XCTAssertEqual(store.lastMerge, "main")

        let moved = FakeSessionGitService(
            statuses: [status], links: [link(pullRequest()), link(pullRequest(sha: "def5678"))]
        )
        let other = await loaded(moved)
        await other.merge(access: nil)
        let none = await moved.merges
        XCTAssertTrue(none.isEmpty)
        XCTAssertEqual(other.mergeNotice?.title, "그사이 내용이 바뀌어 보내지 않았어요")
    }

    func testMergeIsBlockedWithAReasonForEachUnreadyState() async {
        let cases: [(SessionPullRequest, String)] = [
            (pullRequest(state: "draft"), "초안 PR이라 병합할 수 없어요."),
            (pullRequest(state: "closed"), "닫힌 PR이라 병합할 수 없어요."),
            (pullRequest(state: "merged"), "이미 병합된 PR이에요."),
            (pullRequest(state: "new_state"), "PR 상태를 확인하지 못해 병합할 수 없어요."),
            (pullRequest(mergeable: "conflicting"), "main 브랜치와 충돌해요. 충돌을 풀어야 병합할 수 있어요."),
            (pullRequest(checks: "failure"), "실패한 검사가 있어 병합할 수 없어요."),
            (pullRequest(checks: "pending"), "검사가 끝나야 병합할 수 있어요."),
            (pullRequest(sha: ""), "PR의 마지막 커밋을 확인하지 못해 병합할 수 없어요.")
        ]
        for (pullRequest, reason) in cases {
            let service = FakeSessionGitService(statuses: [SessionGitStatus(branch: "feat/a")], links: [link(pullRequest)])
            let store = await loaded(service)
            XCTAssertEqual(store.mergeBlocker(access: nil), reason)
            await store.merge(access: nil)
            let merges = await service.merges
            XCTAssertTrue(merges.isEmpty)
        }
    }

    func testDiffRefusalDoesNotBlockCommit() async {
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", files: [edited])], links: [link(nil)],
            diffError: .serverRefused(code: "git_diff_failed", message: "diff failed")
        )
        let store = await loaded(service)
        store.message = "고침"
        XCTAssertEqual(store.diffNotice?.detail, "diff failed (git_diff_failed)")
        XCTAssertNil(store.commitBlocker(access: nil))
    }

    func testReadonlyAndLostConnectionsKeepButtonsWithReason() async {
        let host = RemoteHostProfile(
            id: "h", label: "Desk", baseURL: URL(fileURLWithPath: "/"), scope: .readonly
        )
        let access = ConnectionState(profiles: [host], activeProfileId: "h").sessionGitAccessBlocker
        XCTAssertEqual(access, "읽기 전용 연결이라 커밋, 푸시, 병합을 할 수 없어요.")
        XCTAssertEqual(ConnectionState().sessionGitAccessBlocker, "연결 상태를 확인하세요.")
        let service = FakeSessionGitService(
            statuses: [SessionGitStatus(branch: "feat/a", files: [edited])], links: [link(pullRequest())]
        )
        let store = await loaded(service)
        store.message = "고침"
        for reason in [store.commitBlocker(access: access), store.pushBlocker(.work, access: access), store.mergeBlocker(access: access)] {
            XCTAssertEqual(reason, access)
        }
    }

    #if canImport(AppKit)
    private func assertFits<Content: View>(_ view: Content, width: CGFloat = 328, line: UInt = #line) {
        for size in [DynamicTypeSize.large, .accessibility3] {
            for scheme in [ColorScheme.light, .dark] {
                let host = NSHostingController(
                    rootView: view.dynamicTypeSize(size).environment(\.colorScheme, scheme)
                )
                let measured = host.sizeThatFits(in: CGSize(width: width, height: 4_000))
                XCTAssertLessThanOrEqual(measured.width, width + 0.5, line: line)
                XCTAssertGreaterThan(measured.height, 48 * 4, line: line)
            }
        }
    }

    func testCardsFitSmallPhonesInEveryState() async {
        let status = SessionGitStatus(
            branch: "feat/apply-window-with-a-very-long-branch-name", ahead: 2, files: [edited, added, staged, conflicted], truncated: true
        )
        let ready = await loaded(FakeSessionGitService(statuses: [status], links: [link(pullRequest())]))
        assertFits(SessionGitCards(store: ready, access: nil, onChanged: {}))
        let refused = await loaded(FakeSessionGitService(
            statuses: [status], links: [link(nil, connected: false)],
            diffError: .serverRefused(code: "forbidden", message: "mobile:readonly cannot write")
        ))
        assertFits(SessionGitCards(store: refused, access: "읽기 전용 연결이라 커밋, 푸시, 병합을 할 수 없어요.", onChanged: {}))
        assertFits(SessionGitCards(store: SessionGitStore(), access: "연결 상태를 확인하세요.", onChanged: {}))
    }

    func testPanelIsTheSameForUnknownAndLocalProviders() {
        let connection = ConnectionStore(
            initialState: ConnectionState(), reducer: ConnectionReducer(), effectHandler: { _, _ in }
        )
        let heights = [nil, "처음-보는-프로바이더", "local-llm"].map { provider in
            let session = ProjectSessionSummary(
                id: "s1", projectId: "p1", title: "대화", status: "idle", provider: provider
            )
            let panel = SessionGitPanel(session: session, connection: connection, revision: 0, onChanged: {})
            return NSHostingController(rootView: panel).sizeThatFits(in: CGSize(width: 328, height: 4_000)).height
        }
        XCTAssertGreaterThan(heights[0], 48 * 4)
        XCTAssertEqual(Set(heights).count, 1)
    }
    #endif
}
