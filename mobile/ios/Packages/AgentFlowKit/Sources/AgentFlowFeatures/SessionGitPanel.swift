import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct SessionGitPanel: View {
    struct Identity: Hashable {
        let scope: DirectoryScope
        let sessionID: String
    }

    let session: ProjectSessionSummary
    let connection: ConnectionStore
    let revision: Int
    let refresh: Int
    let onChanged: () -> Void
    private let connect: @MainActor (ConnectionState) -> (any SessionGitService)?
    @State private var store = SessionGitStore()
    @State private var synced: Int

    init(
        session: ProjectSessionSummary, connection: ConnectionStore, revision: Int, refresh: Int = 0,
        onChanged: @escaping () -> Void,
        connect: @escaping @MainActor (ConnectionState) -> (any SessionGitService)? = { $0.workspace?.sessionGitClient() }
    ) {
        self.session = session
        self.connection = connection
        self.revision = revision
        self.refresh = refresh
        self.onChanged = onChanged
        self.connect = connect
        _synced = State(initialValue: refresh)
    }

    var body: some View {
        SessionGitCards(store: store, access: connection.state.sessionGitAccessBlocker, onChanged: onChanged)
            .task(id: revision) {
                let syncing = refresh != synced
                if store.running == nil { synced = refresh }
                await load(store, syncing: syncing)
            }
            .onChange(of: store.needsSignIn) { _, needed in
                if needed { connection.send(.sessionUnauthorized) }
            }
    }

    func load(_ store: SessionGitStore, syncing: Bool) async {
        store.attach(connect(connection.state), sessionID: session.id)
        let mayWrite = connection.state.sessionGitAccessBlocker == nil
        await store.reload(syncing: syncing && mayWrite ? session.projectId : nil)
    }
}

extension ConnectionState {
    var sessionGitAccessBlocker: String? {
        guard let activeProfile, !requiresRepair, health?.ok != false else { return "연결 상태를 확인하세요." }
        return activeProfile.scope == .standard ? nil : "읽기 전용 연결이라 커밋, 푸시, 병합을 할 수 없어요."
    }
}

struct SessionGitCards: View {
    let store: SessionGitStore
    let access: String?
    let onChanged: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "바뀐 파일")
            SessionGitDiffCard(store: store)
            SectionHeading(text: "커밋과 푸시")
            SessionGitCommitCard(store: store, access: access, run: run)
            SectionHeading(text: "PR 보기와 병합")
            SessionGitPullRequestCard(store: store, access: access, run: run)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func run(_ action: @escaping @MainActor () async -> Void) {
        Task {
            await action()
            onChanged()
        }
    }
}

private typealias SessionGitRun = @MainActor (@escaping @MainActor () async -> Void) -> Void

private struct SessionGitCardFrame<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) { content() }
            .padding(AgentFlowSpace.u4)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
    }
}

private struct SessionGitText: View {
    @Environment(\.colorScheme) private var colorScheme
    let text: String
    var strong = false

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        Text(text)
            .font(strong ? AgentFlowFont.title : AgentFlowFont.xxs)
            .foregroundStyle(strong ? palette.fg : palette.fg2)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

private struct SessionGitCounts: View {
    @Environment(\.colorScheme) private var colorScheme
    let additions: Int
    let deletions: Int

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack(spacing: AgentFlowSpace.u1_5) {
            Text("+\(additions)").foregroundStyle(palette.diffAdd)
            Text("−\(deletions)").foregroundStyle(palette.diffDel)
        }
        .font(AgentFlowFont.monoXxs)
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(additions)줄 늘고 \(deletions)줄 줄었어요")
    }
}

private struct SessionGitNoticeView: View {
    let notice: SessionGitNotice

    var body: some View {
        InlineNotice(tone: .failed, icon: "exclamationmark.triangle", title: notice.title, detail: notice.detail)
    }
}

private struct SessionGitMoreButton: View {
    let title: String
    let action: () -> Void

    var body: some View {
        Button(title, action: action).buttonStyle(SurfaceSecondaryButtonStyle())
    }
}

private struct SessionGitDiffCard: View {
    let store: SessionGitStore
    @State private var opened: Set<String>?
    @State private var limit = SessionGitLimit.files

    var body: some View {
        SessionGitCardFrame {
            if let files = store.diff {
                if files.isEmpty {
                    SessionGitText(text: "바뀐 파일이 없어요", strong: true)
                } else {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                        Text("바뀐 파일 \(files.count)개")
                            .font(AgentFlowFont.title)
                            .accessibilityIdentifier("session-git-diff")
                        SessionGitCounts(
                            additions: files.reduce(0) { $0 + $1.additions },
                            deletions: files.reduce(0) { $0 + $1.deletions }
                        )
                    }
                    ForEach(files.prefix(limit)) { file in
                        SessionGitDiffFileRow(file: file, isOpen: isOpen(file, first: files.first)) {
                            toggle(file, first: files.first)
                        }
                    }
                    if files.count > limit {
                        SessionGitMoreButton(title: "파일 \(files.count - limit)개 더 보기") { limit += SessionGitLimit.files }
                    }
                }
            } else if let notice = store.diffNotice {
                SessionGitNoticeView(notice: notice)
            } else {
                SessionGitText(text: store.isAttached ? "바뀐 파일을 읽고 있어요." : "연결 상태를 확인하세요.")
            }
        }
    }

    private func isOpen(_ file: DiffFile, first: DiffFile?) -> Bool {
        opened?.contains(file.id) ?? (file.id == first?.id)
    }

    private func toggle(_ file: DiffFile, first: DiffFile?) {
        var next = opened ?? Set([first?.id].compactMap { $0 })
        if next.remove(file.id) == nil { next.insert(file.id) }
        opened = next
    }
}

private enum SessionGitLimit {
    static let files = 50
    static let lines = 200
}

private struct SessionGitDiffFileRow: View {
    @Environment(\.colorScheme) private var colorScheme
    let file: DiffFile
    let isOpen: Bool
    let onToggle: () -> Void
    @State private var limit = SessionGitLimit.lines

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
        VStack(alignment: .leading, spacing: 0) {
            Button(action: onToggle) {
                HStack(spacing: AgentFlowSpace.u2) {
                    Image(systemName: isOpen ? "chevron.down" : "chevron.right")
                        .foregroundStyle(palette.fg3)
                        .accessibilityHidden(true)
                    Text(file.path)
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg)
                        .multilineTextAlignment(.leading)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    SessionGitCounts(additions: file.additions, deletions: file.deletions)
                }
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(minHeight: AgentFlowLayout.controlMinHeight)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(isOpen ? "펼침" : "접힘")
            if isOpen {
                Rectangle().fill(palette.line).frame(height: AgentFlowBorder.hairline)
                if file.lines.isEmpty {
                    SessionGitText(text: "보여 줄 글자 변경이 없어요.").padding(AgentFlowSpace.u3)
                } else {
                    ScrollView(.horizontal, showsIndicators: false) {
                        VStack(alignment: .leading, spacing: 0) {
                            ForEach(file.lines.prefix(limit)) { line in row(line, palette: palette) }
                        }
                    }
                    if file.lines.count > limit {
                        SessionGitMoreButton(title: "\(file.lines.count - limit)줄 더 보기") { limit += SessionGitLimit.lines }
                            .padding(AgentFlowSpace.u2)
                    }
                }
            }
        }
        .background(shape.fill(palette.sunk))
        .clipShape(shape)
        .overlay(shape.strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    private func row(_ line: DiffHunkLine, palette: AgentFlowPalette) -> some View {
        let color: Color = switch line.kind {
        case .addition: palette.diffAdd
        case .deletion: palette.diffDel
        case .context: palette.fg
        }
        let marker = switch line.kind {
        case .addition: "+ "
        case .deletion: "− "
        case .context: "  "
        }
        return HStack(spacing: AgentFlowSpace.u1_5) {
            Text((line.newLine ?? line.oldLine).map(String.init) ?? "")
                .foregroundStyle(palette.fg4)
                .frame(minWidth: AgentFlowSpace.u8, alignment: .trailing)
            Text(marker + line.text).foregroundStyle(color)
        }
        .font(AgentFlowFont.monoSmall)
        .fixedSize()
        .padding(.horizontal, AgentFlowSpace.u2)
        .padding(.vertical, AgentFlowSpace.u0_5)
    }
}

private struct SessionGitCommitCard: View {
    @Environment(\.colorScheme) private var colorScheme
    @Bindable var store: SessionGitStore
    let access: String?
    let run: SessionGitRun
    @State private var limit = SessionGitLimit.files
    @FocusState private var focused: Bool

    var body: some View {
        SessionGitCardFrame {
            if let status = store.status {
                route(status)
                files(status)
            } else if store.isAttached, store.statusNotice == nil {
                SessionGitText(text: "Git 상태를 읽고 있어요.")
            }
            if let notice = store.statusNotice {
                SessionGitNoticeView(notice: notice).accessibilityIdentifier("session-git-status-notice")
            }
            messageField
            commitButton
            if let commit = store.lastCommit {
                InlineNotice(
                    tone: .done, icon: "checkmark.circle", title: "커밋했어요",
                    detail: commit.sha.isEmpty
                        ? "파일 \(commit.fileCount)개" : "\(commit.sha.prefix(7)) · 파일 \(commit.fileCount)개"
                )
                .accessibilityIdentifier("session-git-committed")
            }
            pushButtons
            if let destination = store.lastPush {
                InlineNotice(
                    tone: .done, icon: "checkmark.circle", title: "\(destination)에 올렸어요",
                    detail: "커밋하지 않은 파일은 보내지 않았어요."
                )
                .accessibilityIdentifier("session-git-pushed")
            }
            if let notice = store.gitNotice {
                SessionGitNoticeView(notice: notice).accessibilityIdentifier("session-git-notice")
            }
        }
    }

    @ViewBuilder
    private func route(_ status: SessionGitStatus) -> some View {
        SessionGitText(
            text: "\(status.pushableBranch ?? status.branch ?? "브랜치 정보 없음") → \(store.baseBranch ?? "기본 브랜치 정보 없음")",
            strong: true
        )
    }

    @ViewBuilder
    private func files(_ status: SessionGitStatus) -> some View {
        SessionGitText(text: "커밋할 파일 \(store.selectedFiles.count)/\(status.files.count)")
        if status.truncated {
            SessionGitText(text: "바뀐 파일이 많아 일부만 보여요. 보이는 파일만 골라 커밋할 수 있어요. 이미 담긴 파일은 여기 안 보여도 함께 커밋돼요.")
        }
        ForEach(status.files.prefix(limit)) { file in fileRow(file) }
        if status.files.count > limit {
            SessionGitMoreButton(title: "파일 \(status.files.count - limit)개 더 보기") { limit += SessionGitLimit.files }
        }
    }

    private func fileRow(_ file: SessionGitFile) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let selected = store.isSelected(file)
        let detail: String? = if file.isConflicted {
            "충돌"
        } else if file.isPartlyStaged {
            "담은 부분만 커밋돼요. 담지 않은 변경은 남아요"
        } else {
            file.isStaged ? "이미 담겨 있어 함께 커밋돼요" : nil
        }
        return Button { store.toggle(file) } label: {
            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: selected ? "checkmark.square.fill" : "square")
                    .foregroundStyle(palette.selectionMark(selected: selected))
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(file.originalPath.map { "\($0) → \(file.path)" } ?? file.path)
                        .font(AgentFlowFont.monoSmall)
                        .foregroundStyle(palette.fg)
                        .multilineTextAlignment(.leading)
                    if let detail {
                        Text(detail).font(AgentFlowFont.xxxs).foregroundStyle(palette.fg3)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let counts = store.counts(for: file) {
                    SessionGitCounts(additions: counts.additions, deletions: counts.deletions)
                }
            }
            .frame(minHeight: AgentFlowLayout.controlMinHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(file.isStaged || store.running != nil || access != nil)
        .accessibilityValue(selected ? "고름" : "고르지 않음")
    }

    private var messageField: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            SessionGitText(text: "무엇을 바꿨나요")
            TextField("예: 신청 마감일 표시", text: $store.message, axis: .vertical)
                .textFieldStyle(.plain)
                .font(AgentFlowFont.body)
                .focused($focused)
                .disabled(store.running != nil || access != nil)
                .padding(.horizontal, AgentFlowSpace.u3)
                .padding(.vertical, AgentFlowSpace.u2)
                .frame(minHeight: AgentFlowLayout.controlMinHeight)
                .background(palette.s2, in: RoundedRectangle(cornerRadius: AgentFlowRadius.md))
                .overlay(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.md)
                        .strokeBorder(palette.fieldBorder(focused: focused))
                )
                .accessibilityLabel("무엇을 바꿨나요")
                .accessibilityIdentifier("session-git-message")
        }
    }

    @ViewBuilder
    private var commitButton: some View {
        let blocker = store.commitBlocker(access: access)
        Button(store.running == .commit ? "커밋하는 중" : "커밋") {
            focused = false
            run { await store.commit(access: access) }
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
        .disabled(blocker != nil)
        .accessibilityIdentifier("session-git-commit")
        if let blocker { SessionGitText(text: blocker) }
    }

    @ViewBuilder
    private var pushButtons: some View {
        let branch = store.status?.pushableBranch
        let base = store.baseBranch
        let baseTitle: String = "\(base ?? "기본 브랜치")에 바로 푸시"
        let work = store.pushBlocker(.work, access: access)
        let direct = store.pushBlocker(.base, access: access)
        if let status = store.status, let branch {
            SessionGitText(text: "보낼 곳은 origin이에요. 지금 브랜치는 \(branch), 앞선 커밋은 \(status.ahead)개, 뒤처진 커밋은 \(status.behind)개예요. 처음 올리는 브랜치는 앞선 커밋이 0개로 보여요.")
        }
        if branch == nil || branch != base {
            Button(store.running == .push(.work) ? "푸시하는 중" : "작업 브랜치에 푸시") {
                run { await store.push(.work, access: access) }
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .disabled(work != nil)
            .accessibilityHint(branch.map { "origin/\($0)에 보내요" } ?? "")
            .accessibilityIdentifier("session-git-push-work")
        }
        Button(store.running == .push(.base) ? "푸시하는 중" : baseTitle) {
            run { await store.push(.base, access: access) }
        }
        .buttonStyle(SurfaceSecondaryButtonStyle())
        .disabled(direct != nil)
        .accessibilityHint(base.map { "origin/\($0)에 바로 보내요" } ?? "")
        .accessibilityIdentifier("session-git-push-base")
        if let reason = work ?? direct { SessionGitText(text: reason) }
    }
}

private struct SessionGitPullRequestCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let store: SessionGitStore
    let access: String?
    let run: SessionGitRun
    @State private var showsFiles = false
    @State private var limit = SessionGitLimit.files

    var body: some View {
        let blocker = store.mergeBlocker(access: access)
        SessionGitCardFrame {
            if let pullRequest = store.link?.pullRequest {
                summary(pullRequest, blocker: blocker)
                if showsFiles { files(pullRequest) }
                if pullRequest.state == "open" { SessionGitText(text: target(pullRequest)) }
            } else if store.linkIsFresh {
                SessionGitText(text: "연결된 PR이 없어요", strong: true)
                if store.link?.connected == false {
                    SessionGitText(text: store.link?.connectionMessage ?? "컴퓨터의 GitHub 연결을 확인하세요.")
                }
            }
            if let notice = store.linkNotice { SessionGitNoticeView(notice: notice) }
            if let notice = store.syncNotice {
                SessionGitNoticeView(notice: notice).accessibilityIdentifier("session-git-sync-notice")
            }
            Button(store.running == .merge ? "병합하는 중" : "병합하기") {
                run { await store.merge(access: access) }
            }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(blocker != nil)
            .accessibilityIdentifier("session-git-merge")
            if let blocker { SessionGitText(text: blocker) }
            if let pullRequest = store.link?.pullRequest {
                Button(showsFiles ? "변경 접기" : filesTitle(pullRequest)) { showsFiles.toggle() }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(pullRequest.files.isEmpty)
                    .accessibilityIdentifier("session-git-pr-files")
            }
            if let base = store.lastMerge {
                InlineNotice(tone: .merged, icon: "checkmark.circle", title: "\(base)에 병합했어요")
                    .accessibilityIdentifier("session-git-merged")
            }
            if let notice = store.mergeNotice {
                SessionGitNoticeView(notice: notice).accessibilityIdentifier("session-git-merge-notice")
            }
        }
    }

    @ViewBuilder
    private func summary(_ pullRequest: SessionPullRequest, blocker: String?) -> some View {
        SessionGitText(text: pullRequest.title, strong: true)
        SessionGitText(text: "PR #\(pullRequest.number) · \(pullRequest.headBranch) → \(pullRequest.baseBranch)")
        StatusPill(text: pill(pullRequest, blocker: blocker), tone: tone(pullRequest, blocker: blocker))
        fact("검사", checks(pullRequest.checks))
        fact("리뷰", review(pullRequest))
        if !pullRequest.linkedIssues.isEmpty {
            fact("닫는 이슈", pullRequest.linkedIssues.map { "#\($0)" }.joined(separator: ", "))
        }
    }

    private func fact(_ name: String, _ value: String) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        return HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
            Text(name)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg3)
                .fixedSize()
            Text(value)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private func files(_ pullRequest: SessionPullRequest) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ForEach(pullRequest.files.prefix(limit)) { file in
            HStack(spacing: AgentFlowSpace.u2) {
                Text(file.path)
                    .font(AgentFlowFont.monoSmall)
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, alignment: .leading)
                SessionGitCounts(additions: file.additions, deletions: file.deletions)
            }
        }
        if pullRequest.files.count > limit {
            SessionGitMoreButton(title: "파일 \(pullRequest.files.count - limit)개 더 보기") { limit += SessionGitLimit.files }
        }
    }

    private func filesTitle(_ pullRequest: SessionPullRequest) -> String {
        pullRequest.changedFiles.map { "바뀐 파일 \($0)개 보기" } ?? "바뀐 파일 수를 확인하지 못했어요"
    }

    private func target(_ pullRequest: SessionPullRequest) -> String {
        let count = pullRequest.changedFiles.map { "바뀐 파일 \($0)개" } ?? "바뀐 파일 수 확인 못 함"
        return "병합하면 PR #\(pullRequest.number)의 커밋을 하나로 합쳐 \(pullRequest.baseBranch)에 넣어요. \(count)."
    }

    private func pill(_ pullRequest: SessionPullRequest, blocker: String?) -> String {
        switch pullRequest.state {
        case "merged": "병합됨"
        case "closed": "닫힘"
        case "draft": "초안"
        default: blocker == nil ? "병합할 수 있음" : "아직 병합할 수 없음"
        }
    }

    private func tone(_ pullRequest: SessionPullRequest, blocker: String?) -> StatusTone {
        if pullRequest.state == "merged" { return .merged }
        return blocker == nil ? .needs : .idle
    }

    private func checks(_ checks: SessionPullRequest.Checks) -> String {
        switch checks.state {
        case "none": "검사 없음"
        case "success": "\(checks.total)개 모두 통과"
        case "failure": "\(checks.total)개 중 \(checks.failed)개 실패"
        case "pending": "\(checks.total)개 중 \(checks.pending)개 진행 중"
        default: "확인하지 못했어요"
        }
    }

    private func review(_ pullRequest: SessionPullRequest) -> String {
        switch pullRequest.reviewDecision {
        case "approved": pullRequest.approvals > 0 ? "\(pullRequest.approvals)명이 승인" : "승인됨"
        case "changes_requested": "수정 요청이 있어요"
        case "review_required": "리뷰가 필요해요"
        default: pullRequest.approvals > 0 ? "\(pullRequest.approvals)명이 승인" : "리뷰 없음"
        }
    }
}
