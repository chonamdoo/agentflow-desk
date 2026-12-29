import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct DirectoryScope: Hashable {
    let profile: String?
    let host: URL?
    let environment: String?
    let permission: String?
    let generation: UInt64
    let attempt: UInt64
    let instance: String?

    init(_ state: ConnectionState) {
        profile = state.requiresRepair ? nil : state.activeProfile?.id
        host = state.activeProfile?.baseURL
        environment = state.activeProfile?.environmentId
        permission = state.activeProfile?.scope.rawValue
        generation = state.pairedGeneration
        attempt = state.pairingAttemptId
        instance = state.health?.instanceId
    }

    static func isInitialInstanceFill(from previous: DirectoryScope, to next: DirectoryScope) -> Bool {
        previous.profile == next.profile
            && previous.host == next.host
            && previous.environment == next.environment
            && previous.permission == next.permission
            && previous.generation == next.generation
            && previous.attempt == next.attempt
            && previous.instance == nil
            && next.instance != nil
    }
}

public struct HostDraftScope: Hashable {
    public let profile: String?
    public let host: URL?
    public let environment: String?
    public let generation: UInt64
    public let attempt: UInt64

    public init(_ state: ConnectionState) {
        profile = state.activeProfile?.id
        host = state.activeProfile?.baseURL
        environment = state.activeProfile?.environmentId
        generation = state.pairedGeneration
        attempt = state.pairingAttemptId
    }

    init(_ scope: DirectoryScope) {
        profile = scope.profile
        host = scope.host
        environment = scope.environment
        generation = scope.generation
        attempt = scope.attempt
    }

    static func preservesDraft(from previous: HostDraftScope, to next: HostDraftScope) -> Bool {
        previous == next
    }
}

struct DirectoryLink: View {
    let title: String
    let detail: String
    var button: String = "열기"
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: AgentFlowSpace.u2) {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(title).font(.headline)
                    Text(detail).font(.footnote).foregroundStyle(.secondary)
                }
                Spacer(minLength: 0)
                Text(button).font(.subheadline.weight(.semibold))
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, AgentFlowSpace.u2)
                    .frame(minHeight: AgentFlowComponentSize.composerButton)
                    .agentFlowCard()
            }
            .padding(.vertical, AgentFlowSpace.u1)
            .contentShape(Rectangle())
        }
        .buttonStyle(TactileCardButtonStyle())
        .accessibilityLabel(title)
        .accessibilityHint(detail)
    }
}

struct ConnectionDirectory: View {
    let connection: ConnectionStore
    let projects: [ProjectSummary]
    let bots: [BotSummary]
    let pair: () -> Void
    let device: () -> Void
    @State private var page: ChannelDestination?
    @State private var next: ChannelAction?

    private enum ChannelAction { case pair, device }

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            SectionHeading(text: "설치한 도구, 채널과 연결 권한")
            ForEach(ChannelDestination.allCases) { item in
                DirectoryLink(title: item.rawValue, detail: item.detail, button: item.button) { page = item }
                Divider()
            }
        }
        .onChange(of: DirectoryScope(connection.state)) { _, _ in page = nil }
        .sheet(item: $page, onDismiss: {
            let action = next
            next = nil
            if action == .pair { pair() }
            if action == .device { device() }
        }) { item in
            NavigationStack {
                if item == .manual {
                    ChannelGuide.manual
                        .toolbar {
                            ToolbarItem(placement: .cancellationAction) { Button("닫기") { page = nil } }
                        }
                } else {
                    let scope = DirectoryScope(connection.state)
                    ChannelBrowser(directory: self, initial: item, scope: scope)
                        .id(scope)
                }
            }
        }
    }

    func showDevice(pairing: Bool) {
        next = pairing ? .pair : .device
        page = nil
    }
}

enum ChannelDestination: String, CaseIterable, Identifiable {
    case all = "연결 탐색"
    case installed = "사용 중인 연결"
    case tools = "MCP 도구"
    case messaging = "메일 · 메신저"
    case social = "소셜"
    case manual = "직접 추가"
    case attention = "조치 필요"

    var id: Self { self }

    var initialFilter: ChannelIndex {
        switch self {
        case .tools: ChannelIndex(group: .tools)
        case .social: ChannelIndex(group: .social)
        case .messaging: ChannelIndex(group: .mail)
        case .installed: ChannelIndex(status: .active, source: .desk)
        case .attention: ChannelIndex(status: .issue)
        case .all, .manual: ChannelIndex()
        }
    }

    var button: String {
        switch self {
        case .all: "탐색"
        case .installed: "관리"
        case .tools: "도구 찾기"
        case .messaging: "채널 찾기"
        case .social: "계정 찾기"
        case .manual: "+ MCP 추가"
        case .attention: "상태 확인"
        }
    }

    var detail: String {
        switch self {
        case .all: "채널 검색 · 승인 티켓 · 외부 수신"
        case .installed: "검사를 통과한 활성 MCP 도구와 연결된 계정"
        case .tools: "서버 설치와 봇별 권한"
        case .messaging: "수신과 답장 승인"
        case .social: "게시할 계정과 승인 범위"
        case .manual: "주소로 MCP 서버 등록 안내"
        case .attention: "연결 오류와 만료된 계정"
        }
    }
}

struct ChannelIndex {
    enum Group: String, CaseIterable {
        case all = "전체"
        case tools = "MCP 도구"
        case mail = "메일 · 메신저"
        case social = "소셜"

        var filterId: String {
            switch self {
            case .all: "channel-filter-all"
            case .tools: "channel-filter-tools"
            case .mail: "channel-filter-mail"
            case .social: "channel-filter-social"
            }
        }
    }

    enum Status: String, CaseIterable {
        case all = "모든 상태"
        case active = "사용 중"
        case issue = "조치 필요"
        case inactive = "미연결"
        case unknown = "확인 필요"

        var rank: Int {
            switch self {
            case .issue: 0
            case .unknown: 1
            case .active: 2
            case .inactive: 3
            case .all: 4
            }
        }
    }

    enum Source: String, CaseIterable {
        case all = "모든 출처"
        case catalog = "목록"
        case desk = "등록됨"
    }

    enum Order: String, CaseIterable {
        case original = "기본순"
        case name = "이름순"
        case state = "상태순"
    }

    enum Entry: Identifiable {
        case tool(WorkspaceClient.ToolCatalog.Entry)
        case installed(McpInstallSummary)
        case channel(ConnectorHealthSummary)
        case service(String)

        var id: String {
            switch self {
            case .tool(let value): "tool-" + value.id
            case .installed(let value): "installed-" + value.id
            case .channel(let value): "channel-" + value.id
            case .service(let value): "service-" + value
            }
        }

        var name: String {
            switch self {
            case .tool(let value): value.titleKo
            case .installed(let value): value.titleKo
            case .channel(let value): value.kindDisplayKo
            case .service(let value): value
            }
        }

        var category: Group {
            switch self {
            case .installed, .tool: .tools
            case .channel(let value): Self.channelGroup(value.kind)
            case .service(let value): Self.channelGroup(value)
            }
        }

        static func channelGroup(_ kind: String) -> Group {
            ["x", "threads", "linkedin"].contains(kind.lowercased()) ? .social : .mail
        }

        var source: Source {
            switch self {
            case .installed, .channel: .desk
            case .tool, .service: .catalog
            }
        }

        var status: Status {
            switch self {
            case .tool, .service: return .unknown
            case .installed(let item):
                if !item.enabled { return .inactive }
                if let ok = item.lastTestOk { return ok ? .active : .issue }
                return .unknown
            case .channel(let item):
                switch item.state.lowercased() {
                case "connected": return .active
                case "disconnected": return .inactive
                case "paused", "error", "reconnecting": return .issue
                default: return .unknown
                }
            }
        }

        var caption: String {
            let state = switch self {
            case .channel(let item): item.stateLabelKo
            case .installed: status.rawValue
            case .tool, .service: source.rawValue
            }
            return "\(category.rawValue) · \(state)"
        }

        var summary: String {
            switch self {
            case .channel(let item):
                "\(item.label) · \(ChannelCapability.resolve(kind: item.kind).summaryKo)"
            case .installed(let item):
                "\(item.transport) · \(McpBotScope.resolve(targetBotIds: item.targetBotIds).labelKo)"
            case .tool, .service: detail
            }
        }

        var detail: String {
            switch self {
            case .tool(let item): item.summaryKo
            case .installed(let item): "설치됨 · \(item.transport) · \(status.rawValue)"
            case .channel(let item): "\(item.label) · \(item.stateLabelKo)"
            case .service: category == .social ? "게시 권한 안내" : "수신과 발송 승인 안내"
            }
        }
    }

    static var management: ChannelIndex { ChannelIndex(source: .desk) }

    var group = Group.all
    var status = Status.all
    var source = Source.all
    var order = Order.original
    var query = ""

    var filtered: Bool {
        group != .all || status != .all || source != .all || !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    func resultTitle(count: Int, isComplete: Bool) -> String? {
        guard isComplete || count > 0 else { return nil }
        let title = !isComplete ? "확인된 연결" : (filtered ? "검색 결과" : "전체 연결")
        return "\(title) · \(count)"
    }

    func filter(_ entries: [Entry]) -> [Entry] {
        let needle = query.trimmingCharacters(in: .whitespacesAndNewlines)
        let matches = entries.filter { item in
            (group == .all || item.category == group)
                && (status == .all || item.status == status)
                && (source == .all || item.source == source)
                && (needle.isEmpty || "\(item.name) \(item.detail)".localizedStandardContains(needle))
        }
        switch order {
        case .original: return matches
        case .name: return matches.sorted { $0.name.localizedStandardCompare($1.name) == .orderedAscending }
        case .state: return matches.sorted { $0.status.rank < $1.status.rank }
        }
    }
}

private struct ConnectionCard: View {
    let entry: ChannelIndex.Entry
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var typeSize

    private var symbol: String {
        switch entry.category {
        case .mail: "envelope"
        case .social: "person.2"
        case .tools: "wrench.and.screwdriver"
        case .all: "link"
        }
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            HStack(spacing: AgentFlowSpace.u2_5) {
                Image(systemName: symbol)
                    .font(.title3)
                    .dynamicTypeSize(...DynamicTypeSize.xxxLarge)
                    .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
                    .agentFlowCard(elevated: false, cornerRadius: AgentFlowRadius.sm)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text(verbatim: entry.name).font(.headline)
                    Text(verbatim: entry.caption)
                        .font(.caption)
                        .foregroundStyle(palette.fg2)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if !accessibilitySize {
                    action(palette)
                }
            }
            Text(verbatim: entry.summary).font(.body)
            if accessibilitySize { action(palette) }
        }
        .multilineTextAlignment(.leading)
        .fixedSize(horizontal: false, vertical: true)
        .padding(AgentFlowLayout.connectionCardInset)
        .frame(maxWidth: .infinity, alignment: .leading)
        .foregroundStyle(palette.fg)
        .agentFlowCard(elevated: false, cornerRadius: AgentFlowRadius.md)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }

    private var accessibilitySize: Bool { typeSize.isAccessibilitySize }

    private func action(_ palette: AgentFlowPalette) -> some View {
        Text(entry.source == .desk ? "관리" : "상세")
            .font(.footnote.weight(.semibold))
            .fixedSize(horizontal: true, vertical: false)
            .frame(minWidth: AgentFlowComponentSize.controlSm, minHeight: AgentFlowComponentSize.composerButton)
            .padding(.horizontal, AgentFlowSpace.u3_5)
            .foregroundStyle(palette.accentTintInk)
            .background(palette.accentTint, in: RoundedRectangle(cornerRadius: AgentFlowRadius.lg))
    }
}

private struct ChannelBrowser: View {
    let directory: ConnectionDirectory
    let initial: ChannelDestination
    let scope: DirectoryScope
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var scheme
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    @State private var filters = ChannelIndex()
    @State private var seeded = false
    @State private var loadGeneration: UInt64 = 0
    @State private var rows = [ChannelIndex.Entry]()
    @State private var errors = [String]()
    @State private var loading = true
    @State private var revision = 0
    @State private var tab = "탐색"

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
                if tab != "탐색" { sections }
                switch tab {
                case "페어링":
                    DirectoryLink(title: "기기 연결", detail: "데스크톱에서 생성한 QR 코드로 연결합니다.") { directory.showDevice(pairing: true) }
                case "기기 상태":
                    DirectoryLink(title: "기기와 업데이트", detail: "현재 연결과 등록 기기 확인") { directory.showDevice(pairing: false) }
                case "승인 티켓":
                    ChannelTicketsSectionView(connection: directory.connection, scope: scope).id(scope)
                case "외부 수신":
                    InboundPreview(scope: scope, channels: rows.filter { $0.category != .tools }) { channel in
                        filters = ChannelIndex(group: channel?.category ?? .all, query: channel?.name ?? "")
                        tab = "탐색"
                    }.id(scope)
                default: search
                }
            }
            .padding([.horizontal, .bottom], AgentFlowLayout.connectionCardInset)
            .padding(.top, tab == "탐색" ? AgentFlowSpace.u0_5 + AgentFlowBorder.hairline : AgentFlowLayout.connectionCardInset)
        }
        .scrollDismissesKeyboard(.interactively)
        .screenBackground(AgentFlowPalette.resolved(for: scheme))
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .navigationTitle("연결 · 채널")
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("닫기") { dismiss() } }
        }
        .onAppear {
            guard !seeded else { return }
            filters = initial.initialFilter
            seeded = true
        }
        .task(id: revision) { await load() }
        .onChange(of: realtimeSignals.connectorRevision) { _, _ in
            Task { await load(preserveContent: true) }
        }
    }

    private var sections: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack {
                ForEach(["탐색", "페어링", "승인 티켓", "외부 수신", "기기 상태"], id: \.self) { title in
                    Button(title) { tab = title }
                        .frame(minHeight: AgentFlowComponentSize.composerButton)
                        .foregroundStyle(tab == title ? palette.accent : palette.fg2)
                        .accessibilityAddTraits(tab == title ? .isSelected : [])
                }
            }
        }
    }

    private var searchControls: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
            sections
            ViewThatFits(in: .horizontal) {
                HStack {
                    Text("연결 탐색").font(.headline).fixedSize()
                    Spacer()
                    browseActions.fixedSize()
                }
                VStack(alignment: .leading) {
                    Text("연결 탐색").font(.headline)
                    browseActions
                }
            }
            HStack {
                WorkspaceSearchField(text: $filters.query, prompt: "이름 또는 설명 검색") {}
                picker("정렬", $filters.order)
            }
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u1) {
                ForEach(ChannelIndex.Group.allCases, id: \.self) { group in
                    FilterChip(title: group.rawValue, isSelected: group == filters.group) {
                        filters.group = group
                    }
                    .accessibilityIdentifier(group.filterId)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                picker("상태", $filters.status)
                picker("출처", $filters.source)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    @ViewBuilder private var search: some View {
        let entries = filters.filter(rows)
        searchControls
        if loading { ProgressView("연결 목록 확인 중") }
        ForEach(errors, id: \.self) { message in
            RefusalNoticeBanner(title: message, detail: "연결과 권한을 확인한 뒤 새로 고침을 누르세요.")
        }
        if !loading, let title = filters.resultTitle(count: entries.count, isComplete: errors.isEmpty) {
            Text(title)
                .font(.body.weight(.semibold))
                .frame(minHeight: AgentFlowLayout.connectionResultHeadingMinHeight)
                .accessibilityAddTraits(.isHeader)
            if entries.isEmpty {
                if filters.filtered {
                    EmptyStateCard(title: "검색 결과가 없습니다", detail: "검색어나 필터를 변경하세요.", actionTitle: "전체 보기") { filters = ChannelIndex() }
                } else {
                    EmptyStateCard(title: "연결 목록이 비어 있습니다", detail: "연결을 추가한 뒤 다시 불러오세요.", actionTitle: "새로 고침") { revision += 1 }
                }
            }
        }
        ForEach(entries) { item in
            NavigationLink {
                ChannelDetails(scope: scope, entry: item, projects: directory.projects, bots: directory.bots)
            } label: {
                ConnectionCard(entry: item)
            }.buttonStyle(TactileCardButtonStyle())
        }
    }

    private var browseActions: some View {
        HStack(spacing: AgentFlowSpace.u2) {
            Button("연결 관리") { filters = .management }
                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            NavigationLink("MCP 추가") { ChannelGuide.manual }
                .buttonStyle(SurfaceSecondaryButtonStyle(fillsWidth: false))
            Button { revision += 1 } label: {
                Image(systemName: "arrow.clockwise")
                    .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
            }
            .accessibilityLabel("새로 고침")
            .disabled(loading)
        }
        .font(.subheadline)
    }

    private func picker<T: CaseIterable & Hashable & RawRepresentable>(_ title: String, _ value: Binding<T>) -> some View where T.RawValue == String {
        Picker(title, selection: value) {
            ForEach(Array(T.allCases), id: \.self) { option in Text(option.rawValue).tag(option) }
        }.pickerStyle(.menu).frame(minHeight: AgentFlowComponentSize.composerButton)
    }

    private func load(preserveContent: Bool = false) async {
        loadGeneration &+= 1
        let generation = loadGeneration
        if !preserveContent {
            rows = []
            errors = []
            loading = true
        }
        defer {
            if !Task.isCancelled && loadGeneration == generation {
                loading = false
            }
        }
        let connection = directory.connection
        guard scope.profile != nil, let client = connection.state.workspace else {
            if loadGeneration == generation {
                errors = ["등록된 기기를 확인하세요"]
            }
            return
        }
        let request = WorkspaceRequest(connection.state)
        var nextRows = [ChannelIndex.Entry]()
        var nextErrors = [String]()
        do {
            let accounts = try await client.channelAccounts()
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection) else { return }
            nextRows += accounts.map(ChannelIndex.Entry.channel)
            let services = ["Gmail", "Slack", "Discord", "Telegram", "WhatsApp", "IMAP", "Threads", "LinkedIn", "X"]
            nextRows += services.filter { name in !accounts.contains { $0.kindDisplayKo == name } }.map(ChannelIndex.Entry.service)
        } catch {
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection, error: error) else { return }
            nextErrors.append("계정을 불러오지 못했습니다")
        }
        do {
            let installed = try await client.installedTools()
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection) else { return }
            nextRows += installed.map(ChannelIndex.Entry.installed)
        } catch {
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection, error: error) else { return }
            nextErrors.append("설치한 도구를 불러오지 못했습니다")
        }
        do {
            let catalog = try await client.toolCatalog()
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection) else { return }
            var ids = Set<String>()
            nextRows += catalog.entries.filter { ids.insert($0.id).inserted }.map(ChannelIndex.Entry.tool)
        } catch {
            guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection, error: error) else { return }
            nextErrors.append("도구 목록을 불러오지 못했습니다")
        }
        guard loadGeneration == generation, scope == DirectoryScope(connection.state), request.accepts(connection) else { return }
        errors = nextErrors
        if !preserveContent || nextErrors.count < 3 || !nextRows.isEmpty {
            rows = nextRows
        }
    }
}

private struct ChannelTicketsSectionView: View {
    @Environment(\.colorScheme) private var scheme
    @Environment(\.deskRealtimeSignals) private var realtimeSignals
    let connection: ConnectionStore
    let scope: DirectoryScope
    @State private var tickets: [ChannelActionTicketSummary]?
    @State private var isLoading = false
    @State private var errorMessage: String?
    @State private var loadGeneration: UInt64 = 0

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: scheme)
        let refreshToken = realtimeSignals.channelTicketRevision
            &+ realtimeSignals.personalActionRevision
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack {
                SectionHeading(text: "승인 티켓")
                Spacer(minLength: 0)
                Button {
                    Task { await load(expectedScope: scope) }
                } label: {
                    Image(systemName: "arrow.clockwise")
                        .frame(minWidth: AgentFlowComponentSize.composerButton, minHeight: AgentFlowComponentSize.composerButton)
                }
                .accessibilityLabel("새로 고침")
                .disabled(isLoading)
            }
            if let errorMessage {
                RefusalNoticeBanner(title: "승인 티켓을 불러오지 못했습니다", detail: errorMessage)
            }
            if isLoading && tickets == nil {
                ProgressView("승인 티켓 확인 중")
            } else if let tickets {
                if tickets.isEmpty {
                    EmptyStateCard(
                        title: "발급된 승인 티켓이 없습니다",
                        detail: "티켓 발급과 폐기는 데스크톱에서 해 주세요."
                    )
                } else {
                    ForEach(tickets) { ticket in
                        ticketRow(ticket, palette: palette)
                    }
                }
                Text("모바일에서는 발급된 승인 티켓을 조회만 할 수 있어요. 티켓 발급과 폐기는 데스크톱에서 해 주세요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        .task(id: scope) {
            await load(expectedScope: scope)
        }
        .onChange(of: refreshToken) { _, _ in
            Task { await load(expectedScope: scope) }
        }
    }

    private func ticketRow(_ ticket: ChannelActionTicketSummary, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack {
                Text(ticket.actionKey.isEmpty ? ticket.actionId : ticket.actionKey)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                KindTag(ticket.statusLabelKo())
            }
            Text("\(UserFacingCopy.channelName(ticket.provider)) · \(ticket.op)")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text("만료: \(UserFacingCopy.formatIsoDateTimeKo(ticket.expiresAt))")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        loadGeneration &+= 1
        let generation = loadGeneration
        guard expectedScope.profile != nil,
              let client = connection.state.workspace?.wave3ParityClient() else {
            if loadGeneration == generation {
                isLoading = false
                errorMessage = "등록된 기기를 확인하세요."
            }
            return
        }
        let request = WorkspaceRequest(connection.state)
        isLoading = true
        defer {
            if loadGeneration == generation {
                isLoading = false
            }
        }
        do {
            let loaded = try await client.fetchChannelTickets()
            guard loadGeneration == generation, DirectoryScope(connection.state) == expectedScope, request.accepts(connection) else { return }
            tickets = loaded
            errorMessage = nil
        } catch {
            guard loadGeneration == generation, DirectoryScope(connection.state) == expectedScope, request.accepts(connection, error: error) else { return }
            errorMessage = UserFacingCopy.errorMessageKo(error)
        }
    }
}

private struct ChannelDetails: View {
    let scope: DirectoryScope
    let entry: ChannelIndex.Entry
    let projects: [ProjectSummary]
    let bots: [BotSummary]
    @State private var project = ""
    @State private var bot = ""
    @State private var showReview = false
    @State private var showManagement = false

    var body: some View {
        Form {
            Section(entry.name) { Text(entry.detail) }
            switch entry {
            case .tool(let item):
                if let publisher = item.publisher { LabeledContent("제공자", value: publisher) }
                Section("설치 전 확인") {
                    Picker("사용할 프로젝트", selection: $project) {
                        Text(UserFacingCopy.noProjectTitle).tag("")
                        ForEach(projects) { Text($0.name).tag($0.id) }
                    }
                    Picker("사용할 봇", selection: $bot) {
                        Text("연결 안 함").tag("")
                        ForEach(bots) { Text($0.displayName).tag($0.id) }
                    }
                    Text("선택은 이 화면에서만 유지됩니다. 설치와 권한 승인은 데스크톱에서 진행하세요.")
                    Button("실행 내용 확인") { showReview.toggle() }
                }
                if showReview {
                    Section("설치 정보") {
                        LabeledContent("연결 방식", value: item.transport)
                        if let template = item.commandTemplate {
                            Text("카탈로그 명령 템플릿")
                            Text(verbatim: ([template.command] + template.args).joined(separator: " "))
                                .font(.body.monospaced())
                        }
                        Text("파일이나 외부 데이터 변경 권한과 실제 실행 명령을 설치 전에 확인하세요.")
                    }
                }
            case .installed(let item):
                LabeledContent("버전", value: item.pinnedVersion.isEmpty ? "미확인" : item.pinnedVersion)
                LabeledContent("적용 봇", value: McpBotScope.resolve(targetBotIds: item.targetBotIds).labelKo)
                LabeledContent("검사", value: item.lastTestOk.map { $0 ? "통과" : "실패" } ?? "미점검")
                Text(UnifiedConnectionsPolicy.desktopOnlyNotice)
            case .channel(let item):
                LabeledContent("연결 방식", value: item.transportLabelKo)
                LabeledContent("연결된 봇", value: String(item.boundBotCount))
                Button("연결 관리 미리보기") { showManagement = true }
                    .mobileDrawer(isPresented: $showManagement, onDismiss: {}) {
                        ChannelManagementPreview(account: item, projects: projects, bots: bots)
                            .id(ChannelPreviewScope(directory: scope, channel: entry.id))
                    }
                if entry.status == .inactive || entry.status == .issue || item.lastError != nil {
                    Section("연결 복구") {
                        Text("데스크톱의 연결 관리에서 인증 만료 여부를 확인하고 다시 연결하세요.")
                    }
                }
                authorization
                Section("연결 해제") {
                    Text("연결을 해제하면 이 계정을 사용하는 자동화에 영향을 줄 수 있습니다. 데스크톱에서 연결된 봇을 확인한 뒤 해제하세요.")
                }
            case .service: authorization
            }
        }.navigationTitle(entry.name)
    }

    private var authorization: some View {
        Section("로그인과 권한") {
            Text("데스크톱의 연결 관리에서 로그인하세요. 이 기기에 비밀번호나 키를 입력하지 마세요.")
            if entry.category == .social {
                DisclosureGroup("게시 권한 확인") {
                    Text("계정 연결과 게시 승인은 별개입니다. 데스크톱에서 게시할 계정과 공개 범위를 확인하세요.")
                }
            } else {
                Text("수신 범위와 발송 승인 조건을 데스크톱에서 확인하세요.")
            }
        }
    }
}

@MainActor
private enum ChannelGuide {
    static var manual: some View {
        Form {
            Section("MCP 직접 추가") {
                Text("데스크톱에서 연결 · 채널을 열고 MCP 추가를 선택하세요.")
                LabeledContent("연결 방식", value: "HTTPS · SSE · stdio")
                Text("도구 이름과 서버 주소 또는 실행 명령을 확인하세요. 키나 비밀번호를 명령에 포함하지 마세요.")
            }
        }
        .navigationTitle("MCP 직접 추가")
    }
}
