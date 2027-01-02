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
    case command(String)
    case file(String)

    static func active(in text: String, choosingSkill: Bool) -> Self? {
        let trimmed = text.drop(while: \.isWhitespace)
        if trimmed.hasPrefix("/"), !trimmed.contains(where: \.isWhitespace) {
            let token = trimmed.dropFirst()
            return hasSkillPrefix(token) ? .skill(String(token.dropFirst("skill:".count))) : .command(String(token))
        }
        if choosingSkill { return .skill("") }
        return RoomMentionParser.activeQuery(in: text).map(Self.file)
    }

    static func mention(in text: String) -> String {
        guard RoomMentionParser.activeQuery(in: text) == nil else { return text }
        return text + (text.isEmpty || text.last?.isWhitespace == true ? "@" : " @")
    }

    var slash: Bool {
        if case .file = self { return false }
        return true
    }

    func matches(_ entry: ComposerDirectoryEntry) -> Bool {
        switch self {
        case .skill(let prefix):
            return entry.kind == .skill && Self.hasPrefix(entry.name, prefix)
        case .command(let prefix):
            return entry.kind != .file && Self.hasPrefix(entry.name, prefix)
        case .file(let prefix):
            return entry.kind == .file && (prefix.isEmpty || entry.name.localizedStandardContains(prefix))
        }
    }

    private static func hasPrefix(_ name: String, _ prefix: String) -> Bool {
        prefix.isEmpty || name.range(of: prefix, options: [.anchored, .caseInsensitive]) != nil
    }

    private static func hasSkillPrefix<Text: StringProtocol>(_ text: Text) -> Bool {
        text.prefix("skill:".count).lowercased() == "skill:"
    }

    static func normalized(_ name: String, skill: Bool) -> String? {
        let cleaned = skill && hasSkillPrefix(name) ? String(name.dropFirst("skill:".count)) : name
        guard !cleaned.isEmpty, !cleaned.hasPrefix("/"),
              !cleaned.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              !cleaned.contains("@"), !cleaned.contains("\"") else { return nil }
        if skill && cleaned.contains(where: { $0.isWhitespace || $0 == "/" }) { return nil }
        if !skill && cleaned.split(separator: "/").contains("..") { return nil }
        return cleaned
    }

    func inserting(_ name: String, in text: String, kind: ComposerDirectoryEntry.Kind = .skill) -> String? {
        guard let value = Self.normalized(name, skill: slash) else { return nil }
        switch self {
        case .skill, .command:
            let suffix = text == "@" || Self.active(in: text, choosingSkill: false)?.slash == true ? "" : text
            return (kind == .command ? "/\(value) " : "/skill:\(value) ") + suffix
        case .file:
            guard Self.active(in: text, choosingSkill: false) == self, let at = text.lastIndex(of: "@") else { return nil }
            let token = value.contains(where: \.isWhitespace) ? "\"\(value)\"" : value
            return String(text[..<at]) + "@\(token) "
        }
    }
}

struct ComposerDirectorySuggestions: View {
    let target: WorkspaceClient.ComposerDestination
    var provider: String? = nil
    var activeProvider: String? = nil
    var projectSkillTrust: ProjectSkillTrustEvaluation? = nil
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
        var provider: String? = nil
        var activeProvider: String? = nil
    }

    struct Request: Equatable {
        let target: WorkspaceClient.ComposerDestination
        let profile: RemoteHostProfile
        let generation: UInt64
        let skills: Bool
        var provider: String? = nil
        var activeProvider: String? = nil
        let retry: Int

        var key: CacheKey {
            CacheKey(
                target: target, profile: profile, generation: generation, skills: skills,
                provider: provider, activeProvider: activeProvider
            )
        }
    }

    struct DirectoryState {
        private(set) var loaded: Request?
        private(set) var entries: [ComposerDirectoryEntry] = []
        private(set) var failed = false
        private var current: Request?
        private var cacheScope: CacheScope?
        private var cache: [CacheKey: [ComposerDirectoryEntry]] = [:]

        mutating func syncScope(_ next: CacheScope?) {
            guard cacheScope != next else { return }
            cache = [:]
            cacheScope = next
            current = nil
            loaded = nil
            entries = []
            failed = false
        }

        mutating func begin(_ request: Request?, scope: CacheScope?) -> Bool {
            syncScope(scope)
            failed = false
            current = request
            guard let request else {
                loaded = nil
                entries = []
                return false
            }
            if let cached = cache[request.key] {
                entries = cached
                loaded = request
                return true
            }
            loaded = nil
            entries = []
            return true
        }

        mutating func finish(_ fetched: [ComposerDirectoryEntry]?, for request: Request) {
            let requestScope = CacheScope(profile: request.profile, generation: request.generation)
            guard cacheScope == requestScope else { return }
            if let fetched { cache[request.key] = fetched }
            guard current == request else { return }
            if let fetched {
                entries = fetched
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
                let fetched = try await workspace.composerEntries(for: request.target, slash: request.skills, provider: request.provider)
                guard !Task.isCancelled else { return }
                directory.finish(fetched, for: request)
            } catch {
                guard !Task.isCancelled else { return }
                directory.finish(nil, for: request)
            }
        }
    }

    private func request(for query: ComposerDirectoryQuery?) -> Request? {
        guard let query, query.slash || target.hasFiles, let source, source.workspace != nil else { return nil }
        return Request(
            target: target, profile: source.profile, generation: source.generation, skills: query.slash,
            provider: query.slash ? provider : nil, activeProvider: query.slash ? activeProvider : nil, retry: retry
        )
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
            } else if matches.isEmpty, SessionCompactCommand(text) == nil {
                Text(Self.emptyMessage(for: query))
                    .font(AgentFlowFont.ui)
            }
        }
    }

    static func emptyMessage(for query: ComposerDirectoryQuery) -> String {
        switch query {
        case .skill: "일치하는 스킬이 없습니다."
        case .command: "일치하는 스킬·커맨드가 없습니다."
        case .file: "일치하는 파일이 없습니다."
        }
    }

    private func suggestions(for query: ComposerDirectoryQuery, request: Request?) -> [ComposerCandidate] {
        var result = !query.slash && ComposerMentionOptions.showsBots(for: target) ? bots : []
        let files = query.slash ? [] : attachments.map(\.name)
        let remote = request != nil && directory.loaded == request ? directory.entries : []
        var seen = Set<ComposerDirectoryEntry>()
        for raw in files.map({ ComposerDirectoryEntry(name: $0, kind: .file) }) + remote {
            guard let name = ComposerDirectoryQuery.normalized(raw.name, skill: query.slash) else { continue }
            let entry = ComposerDirectoryEntry(
                name: name,
                kind: raw.kind,
                withdrawn: raw.withdrawn,
                source: raw.source,
                isApprovedProjectSkill: raw.isApprovedProjectSkill
            )
            if entry.kind == .skill, let trust = projectSkillTrust, !trust.isSlashSkillAllowed(name, source: entry.source) {
                continue
            }
            guard query.matches(entry), seen.insert(entry).inserted else { continue }
            let draft = text
            let withdrawnNotice: String? = entry.withdrawn.map { info in
                if let replacement = info.replacement, !replacement.isEmpty {
                    return "\(info.reason) 대체 안내: \(replacement)"
                }
                return info.reason
            }
            let badgeText: String? = {
                if entry.withdrawn != nil { return "철회됨" }
                if entry.isApprovedProjectSkill == true { return "승인됨" }
                return nil
            }()
            result.append(ComposerCandidate(
                id: "composer-\(entry.kind.rawValue)-\(name)",
                prefix: query.slash ? "/" : "@",
                title: name,
                detail: Self.detail(for: entry, attached: files.contains(name)),
                badge: badgeText,
                notice: withdrawnNotice
            ) {
                guard draft == text, let updated = query.inserting(name, in: text, kind: entry.kind) else { return }
                choosingSkill = false
                text = updated
                onInsert()
            })
        }
        return result
    }

    private static func detail(for entry: ComposerDirectoryEntry, attached: Bool) -> String {
        switch entry.kind {
        case .skill:
            if let source = entry.source, !source.isEmpty {
                switch source.lowercased() {
                case "user": return "사용자 스킬"
                case "bundled", "product": return "기본 스킬"
                default: return "프로젝트 (\(source))"
                }
            }
            return "스킬"
        case .command: return "커맨드"
        case .file: return attached ? "첨부 파일" : "파일"
        }
    }

    private func attachmentActions(for query: ComposerDirectoryQuery) -> [ComposerCandidate] {
        guard !query.slash, let addFile else { return [] }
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
                .padding(.top, AgentFlowSpace.u0_5)
                .padding(.bottom, AgentFlowSpace.u1)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
