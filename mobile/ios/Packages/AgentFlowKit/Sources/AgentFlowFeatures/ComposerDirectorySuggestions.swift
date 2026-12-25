import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ComposerMentionOptions {
    let bots: Bool
    let files: Bool

    init(target: WorkspaceClient.ComposerDestination?, hasBotTitle: Bool, canAttach: Bool) {
        bots = hasBotTitle && Self.showsBots(for: target)
        files = target != nil && (target?.hasFiles == true || canAttach)
    }

    static func showsBots(for target: WorkspaceClient.ComposerDestination?) -> Bool {
        target == nil || target == .home
    }

    var title: String? {
        if bots { return files ? "봇 · 파일 멘션" : "봇 멘션" }
        return files ? "파일 멘션" : nil
    }
}

enum ComposerDirectoryQuery: Equatable {
    case skill(String)
    case file(String)

    static func active(in text: String, choosingSkill: Bool) -> Self? {
        let trimmed = text.drop(while: \.isWhitespace)
        if trimmed.hasPrefix("/"), !trimmed.contains(where: \.isWhitespace) {
            let token = trimmed.dropFirst()
            return .skill(String(token.hasPrefix("skill:") ? token.dropFirst("skill:".count) : token))
        }
        if choosingSkill { return .skill("") }
        return RoomMentionParser.activeQuery(in: text).map(Self.file)
    }

    static func mention(in text: String) -> String {
        guard RoomMentionParser.activeQuery(in: text) == nil else { return text }
        return text + (text.isEmpty || text.last?.isWhitespace == true ? "@" : " @")
    }

    var skills: Bool {
        if case .skill = self { return true }
        return false
    }

    func matches(_ name: String) -> Bool {
        switch self {
        case .skill(let prefix), .file(let prefix):
            return prefix.isEmpty || name.localizedStandardContains(prefix)
        }
    }

    static func normalized(_ name: String, skill: Bool) -> String? {
        let cleaned = skill && name.hasPrefix("skill:") ? String(name.dropFirst("skill:".count)) : name
        guard !cleaned.isEmpty, !cleaned.hasPrefix("/"),
              !cleaned.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              !cleaned.contains("@"), !cleaned.contains("\"") else { return nil }
        if skill && cleaned.contains(where: { $0.isWhitespace || $0 == "/" }) { return nil }
        if !skill && cleaned.split(separator: "/").contains("..") { return nil }
        return cleaned
    }

    func inserting(_ name: String, in text: String) -> String? {
        guard let value = Self.normalized(name, skill: skills) else { return nil }
        switch self {
        case .skill:
            let suffix = text == "@" || Self.active(in: text, choosingSkill: false)?.skills == true ? "" : text
            return "/skill:\(value) " + suffix
        case .file:
            guard Self.active(in: text, choosingSkill: false) == self, let at = text.lastIndex(of: "@") else { return nil }
            let token = value.contains(where: \.isWhitespace) ? "\"\(value)\"" : value
            return String(text[..<at]) + "@\(token) "
        }
    }
}

struct ComposerDirectorySuggestions: View {
    let target: WorkspaceClient.ComposerDestination
    @Binding var text: String
    @Binding var choosingSkill: Bool
    let bots: [ComposerCandidate]
    let attachments: [ChatAttachmentDraft]
    let addFile: (() -> Void)?
    let onInsert: () -> Void
    @Environment(\.composerUsageSource) private var source
    @State private var directory = DirectoryState()
    @State private var retry = 0

    struct CacheScope: Equatable {
        let profile: RemoteHostProfile
        let generation: UInt64
    }

    struct CacheKey: Hashable {
        let target: WorkspaceClient.ComposerDestination
        let profile: RemoteHostProfile
        let generation: UInt64
        let skills: Bool
    }

    struct Request: Equatable {
        let target: WorkspaceClient.ComposerDestination
        let profile: RemoteHostProfile
        let generation: UInt64
        let skills: Bool
        let retry: Int
    }

    struct DirectoryState {
        private(set) var loaded: Request?
        private(set) var names: [String] = []
        private(set) var failed = false
        private var cacheScope: CacheScope?
        private var cache: [CacheKey: [String]] = [:]

        mutating func syncScope(_ next: CacheScope?) {
            guard cacheScope != next else { return }
            cache = [:]
            cacheScope = next
            loaded = nil
            names = []
            failed = false
        }

        mutating func begin(_ request: Request?, scope: CacheScope?) -> Bool {
            syncScope(scope)
            failed = false
            guard let request else {
                loaded = nil
                names = []
                return false
            }
            let key = CacheKey(
                target: request.target,
                profile: request.profile,
                generation: request.generation,
                skills: request.skills
            )
            if let cached = cache[key] {
                names = cached
                loaded = request
                return false
            }
            loaded = nil
            names = []
            return true
        }

        mutating func finish(_ fetched: [String]?, for request: Request) {
            let requestScope = CacheScope(profile: request.profile, generation: request.generation)
            guard cacheScope == requestScope else { return }
            if let fetched {
                let key = CacheKey(
                    target: request.target,
                    profile: request.profile,
                    generation: request.generation,
                    skills: request.skills
                )
                cache[key] = fetched
                names = fetched
                failed = false
            } else {
                failed = true
            }
            loaded = request
        }
    }

    static func cacheScope(for source: ComposerUsageSource?) -> CacheScope? {
        guard let source, source.workspace != nil else { return nil }
        return CacheScope(profile: source.profile, generation: source.generation)
    }

    var body: some View {
        let query = ComposerDirectoryQuery.active(in: text, choosingSkill: choosingSkill)
        let sourceScope = Self.cacheScope(for: source)
        let request = request(for: query)
        Group {
            if let query {
                results(for: query, request: request)
            } else if ComposerMentionOptions.showsBots(for: target), !bots.isEmpty {
                ComposerCandidateList(title: UserFacingCopy.botsTitle, items: bots)
            }
        }
        .onChange(of: text) { _, _ in choosingSkill = false }
        .onChange(of: sourceScope) { _, next in
            directory.syncScope(next)
        }
        .task(id: request) {
            guard directory.begin(request, scope: sourceScope),
                  let request,
                  let workspace = source?.workspace else { return }
            do {
                let fetched = try await workspace.composerNames(for: request.target, skills: request.skills)
                guard !Task.isCancelled else { return }
                directory.finish(fetched, for: request)
            } catch {
                guard !Task.isCancelled else { return }
                directory.finish(nil, for: request)
            }
        }
    }

    private func request(for query: ComposerDirectoryQuery?) -> Request? {
        guard let query, query.skills || target.hasFiles, let source, source.workspace != nil else { return nil }
        return Request(target: target, profile: source.profile, generation: source.generation, skills: query.skills, retry: retry)
    }

    @ViewBuilder private func results(for query: ComposerDirectoryQuery, request: Request?) -> some View {
        let matches = suggestions(for: query, request: request)
        let items = matches + attachmentActions(for: query)
        if choosingSkill {
            HStack {
                Text("스킬 호출").font(AgentFlowFont.ui.weight(.semibold))
                Spacer()
                Button("닫기") { choosingSkill = false }
                    .frame(minHeight: AgentFlowComponentSize.controlLg)
            }
        }
        if !items.isEmpty {
            ComposerCandidateList(title: nil, items: items)
        }
        if let request {
            if directory.loaded != request {
                ProgressView("목록을 불러오는 중")
            } else if directory.failed {
                Button("목록을 불러오지 못했습니다. 다시 시도") { retry += 1 }
            } else if matches.isEmpty {
                Text(query.skills ? "일치하는 스킬이 없습니다." : "일치하는 파일이 없습니다.")
                    .font(AgentFlowFont.ui)
            }
        }
    }

    private func suggestions(for query: ComposerDirectoryQuery, request: Request?) -> [ComposerCandidate] {
        var result = !query.skills && ComposerMentionOptions.showsBots(for: target) ? bots : []
        let files = query.skills ? [] : attachments.map(\.name)
        let remote = request != nil && directory.loaded == request ? directory.names : []
        var seen = Set<String>()
        for raw in files + remote {
            guard let name = ComposerDirectoryQuery.normalized(raw, skill: query.skills),
                  query.matches(name), seen.insert(name).inserted else { continue }
            let draft = text
            let prefix = query.skills ? "skill" : "file"
            result.append(ComposerCandidate(
                id: "composer-\(prefix)-\(name)",
                prefix: query.skills ? "/" : "@",
                title: name,
                detail: query.skills ? "스킬" : (files.contains(name) ? "첨부 파일" : "파일")
            ) {
                guard draft == text, let updated = query.inserting(name, in: text) else { return }
                choosingSkill = false
                text = updated
                onInsert()
            })
        }
        return result
    }

    private func attachmentActions(for query: ComposerDirectoryQuery) -> [ComposerCandidate] {
        guard !query.skills, let addFile else { return [] }
        return [ComposerCandidate(id: "mention-add-file", prefix: "+", title: "파일 추가", detail: "", select: addFile)]
    }
}

struct ComposerPermissionRow: View {
    let source: ComposerUsageSource
    @State private var expanded = false

    var body: some View {
        let label = source.profile.scope == .standard ? "표준" : "읽기 전용"
        ComposerToolRow(title: "실행 권한", icon: "checkmark.shield", shortcut: label) { expanded.toggle() }
            .accessibilityValue(label)
            .accessibilityHint(expanded ? "권한 설명 접기" : "권한 설명 보기")
        if expanded {
            Text(source.mutationDisabledReason ?? source.profile.scope.permissionSummaryKo)
                .font(AgentFlowFont.ui)
                .padding(.horizontal, AgentFlowSpace.u3)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
