import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum DeskPreference: String, CaseIterable, Identifiable {
    case general = "일반"
    case notifications = "알림과 음성"
    case privacy = "개인정보 · 기기 권한"
    case shortcuts = "단축키"
    case accounts = "프로바이더와 계정"
    case codeReview = "코드 리뷰"
    case approvedMemory = "승인한 기억"
    case personalDevice = "개인 비서 기기·외부 작업"
    case images = "이미지 생성"
    case permissions = "권한 · 프로젝트"
    case bots = "봇 관리"
    case connectors = "연결 · 채널"
    case flow = "작업 흐름과 에이전트"
    case usage = "사용량과 예산"
    case device = "기기와 업데이트"
    case diagnostics = "문제 해결 정보"
    case about = "앱 정보"

    var id: Self { self }

    enum Group: String, CaseIterable {
        case personal = "개인 설정"
        case workspace = "작업 공간"
        case system = "시스템"
    }

    var group: Group {
        switch self {
        case .general, .notifications, .privacy, .shortcuts: .personal
        case .accounts, .codeReview, .approvedMemory, .personalDevice, .images, .permissions, .bots, .connectors, .flow: .workspace
        case .usage, .device, .diagnostics, .about: .system
        }
    }

    var detail: String {
        switch self {
        case .general: "테마 · 표시 언어 · 후속 제안"
        case .notifications: "알림 권한 · 조용한 시간 · 음성 입력"
        case .privacy: "권한 상태 · 진단 미리보기 · 검색 범위 · 사용 통계"
        case .shortcuts: "키보드로 검색하고 닫기"
        case .accounts: "역할별 기본 모델 · 구독 · 대체 계정"
        case .codeReview: "병렬 리뷰 · 리뷰어 슬롯 · 정족수 · 대체 순서"
        case .approvedMemory: "다음 대화 지속 기억 · 원문 확인 · 철회 · 감사 기록"
        case .personalDevice: "기기 일정·연락처 최소 공유 · 외부 작업 승인 · 웹 인계"
        case .images: "이미지 생성 엔진 · 일일 한도"
        case .permissions: "모바일 권한 · 프로젝트 기본값 · 확인 기준"
        case .bots: "봇 목록 · 이름과 색상 · 캐릭터"
        case .connectors: "설치 목록 · 커넥터 상태"
        case .flow: "예약 · QA · 실행 상태 · 사고 내역"
        case .usage: "구독 한도 · 비용 · 예산 알림"
        case .device: "기기 연결 · 페어링 · 앱 업데이트"
        case .diagnostics: "전송 경로 · 결과 코드 · 화면 구성 요소"
        case .about: "앱 버전"
        }
    }

    var symbolName: String {
        switch self {
        case .general: "slider.horizontal.3"
        case .notifications: "bell"
        case .privacy: "hand.raised"
        case .shortcuts: "keyboard"
        case .accounts: "person.crop.circle"
        case .codeReview: "chevron.left.forwardslash.chevron.right"
        case .approvedMemory: "brain"
        case .personalDevice: "iphone"
        case .images: "photo"
        case .permissions: "lock.shield"
        case .bots: "person.2"
        case .connectors: "link"
        case .flow: "arrow.triangle.branch"
        case .usage: "chart.bar"
        case .device: "desktopcomputer"
        case .diagnostics: "wrench.and.screwdriver"
        case .about: "info.circle"
        }
    }

    var searchKeywords: String {
        switch self {
        case .general: "화면과 언어 화면 언어 테마"
        case .notifications: "알림 말하기 음성"
        case .privacy: "개인정보 기기 권한 진단 미리보기 사용 통계 검색 범위"
        case .shortcuts: "단축키 키보드"
        case .accounts: "프로바이더 계정 모델 기본 모델"
        case .codeReview: "코드 리뷰 병렬 리뷰"
        case .approvedMemory: "승인한 기억 기억"
        case .personalDevice: "개인 비서 기기 외부 작업"
        case .images: "이미지 생성"
        case .permissions: "권한과 안전 권한 안전"
        case .bots: "봇 관리 봇"
        case .connectors: "서비스 연결 연결 채널"
        case .flow: "대화 작업 작업 흐름 에이전트"
        case .usage: "사용량 예산 한도"
        case .device: "기기 업데이트"
        case .diagnostics: "이 서버 서버 진단 문제 해결"
        case .about: "앱 정보 버전"
        }
    }

    func title(utilityModelAvailable: Bool) -> String {
        self == .images && utilityModelAvailable ? "이미지와 보조 모델" : rawValue
    }

    static func matches(
        _ raw: String,
        utilityModelAvailable: Bool = false,
        parallelReviewAvailable: Bool = false
    ) -> [Self] {
        let query = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        return allCases.filter { item in
            if item == .codeReview && !parallelReviewAvailable { return false }
            return query.isEmpty || "\(item.group.rawValue) \(item.title(utilityModelAvailable: utilityModelAvailable)) \(item.detail) \(item.searchKeywords)".localizedStandardContains(query)
        }
    }
}

@MainActor
@Observable
final class SettingsModelLoader {
    struct Request: Equatable {
        let session: WorkspaceRequest
        let profile: RemoteHostProfile?
        let scope: DirectoryScope
        let healthy: Bool?
        let retry: Int

        init(_ state: ConnectionState, background: Bool, retry: Int) {
            session = WorkspaceRequest(state)
            profile = state.requiresRepair || background ? nil : state.activeProfile
            scope = DirectoryScope(state)
            healthy = state.health?.ok
            self.retry = retry
        }
    }

    enum Outcome {
        case loaded(WorkspaceClient.ModelSettings)
        case failed(String)
    }

    private var current: Request?
    private var outcome: Outcome?
    @ObservationIgnored private var task: Task<Void, Never>?

    deinit { task?.cancel() }

    func result(for request: Request) -> Outcome? {
        current == request ? outcome : nil
    }

    @discardableResult
    func start(
        _ request: Request,
        connection: ConnectionStore,
        fetch: @escaping @MainActor () async throws -> WorkspaceClient.ModelSettings
    ) -> Task<Void, Never> {
        if request == current, let task { return task }
        task?.cancel()
        current = request
        outcome = nil
        let next = Task { @MainActor [weak self] in
            guard !Task.isCancelled, self?.current == request, request.scope == DirectoryScope(connection.state) else { return }
            do {
                guard request.profile != nil else { throw DomainError.noActiveProfile }
                let value = try await fetch()
                guard !Task.isCancelled, self?.current == request,
                      request.scope == DirectoryScope(connection.state), request.session.accepts(connection) else { return }
                self?.outcome = .loaded(value)
            } catch {
                guard !Task.isCancelled, self?.current == request,
                      request.scope == DirectoryScope(connection.state), request.session.accepts(connection, error: error) else { return }
                self?.outcome = .failed((error as? DomainError)?.userFacingMessageKo ?? "Nara 연결을 확인하세요.")
            }
        }
        task = next
        return next
    }
}

private struct SettingsCloseAction: ToolbarContent {
    let close: () -> Void

    var body: some ToolbarContent {
        if #available(iOS 26.0, macOS 26.0, *) {
            closeItem.sharedBackgroundVisibility(.hidden)
        } else {
            closeItem
        }
    }

    private var closeItem: some ToolbarContent {
        ToolbarItem(placement: .primaryAction) {
            HStack(spacing: 0) {
                AgentFlowCircleIconButton(
                    systemName: "xmark",
                    accessibilityLabel: "설정 닫기",
                    accessibilityIdentifier: "settings-close",
                    placement: .toolbar,
                    action: close
                )
                .keyboardShortcut("w", modifiers: .command)
            }
            .accessibilityElement(children: .contain)
        }
    }
}

enum SettingsHubDetailNavigation {
    static func select(
        _ destination: DeskPreference,
        initialPage: DeskPreference?,
        page: inout DeskPreference?,
        secondaryPage: inout DeskPreference?
    ) {
        if initialPage == .connectors, page == .connectors {
            secondaryPage = destination
        } else {
            page = destination
        }
    }

    static func dismiss(
        initialPage: DeskPreference?,
        page: inout DeskPreference?,
        secondaryPage: inout DeskPreference?
    ) {
        if initialPage == .connectors, page == .connectors {
            secondaryPage = nil
        } else {
            page = nil
        }
    }
}

struct SettingsHub: View {
    let settings: SettingsView
    let router: AppRouter
    let appUpdates: AppUpdateStore?
    let isOnline: Bool
    let hasHostCliUpdate: Bool
    @State private var query: String
    @State private var page: DeskPreference?
    @State private var secondaryPage: DeskPreference?
    @State private var loader = SettingsModelLoader()
    @State private var retry = 0
    @FocusState private var searchFocused: Bool
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var scenePhase

    private let initialPage: DeskPreference?

    init(
        settings: SettingsView,
        router: AppRouter,
        initialPage: DeskPreference? = nil,
        appUpdates: AppUpdateStore? = nil,
        isOnline: Bool = true,
        hasHostCliUpdate: Bool = false,
        initialQuery: String = ""
    ) {
        self.settings = settings
        self.router = router
        self.appUpdates = appUpdates
        self.isOnline = isOnline
        self.hasHostCliUpdate = hasHostCliUpdate
        self.initialPage = initialPage
        _page = State(initialValue: initialPage)
        _query = State(initialValue: initialQuery)
    }

    private var deviceUpdateDotLabel: String? {
        guard isOnline, page != .device, appUpdates?.state.alertsEnabled == true else { return nil }
        let hasAppUpdate = appUpdates?.state.showsHomeNotice == true
        return (hasAppUpdate || hasHostCliUpdate) ? "확인된 새 버전 업데이트 있음" : nil
    }

    var body: some View {
        let connection = settings.connection
        let request = SettingsModelLoader.Request(connection.state, background: scenePhase == .background, retry: retry)
        let images = ImagePreferences(outcome: loader.result(for: request)) { retry += 1 }
        let matches = DeskPreference.matches(
            query,
            utilityModelAvailable: images.utilityModelAvailable,
            parallelReviewAvailable: images.parallelReviewAvailable
        )
        let palette = AgentFlowPalette.resolved(for: scheme)
        let isSearching = !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        if initialPage == .connectors, page == .connectors {
            UnifiedConnectionsView(
                connection: connection,
                bots: settings.bots,
                fallbackInstalls: settings.mcpInstalls,
                fallbackConnectors: settings.connectors,
                fallbackError: settings.connectorsError,
                onBack: router.closeSettings,
                onOpenDevices: {
                    SettingsHubDetailNavigation.select(
                        .device,
                        initialPage: initialPage,
                        page: &page,
                        secondaryPage: &secondaryPage
                    )
                },
                onOpenApprovals: {
                    router.confirmationsPath.removeAll()
                    router.selectedTab = .confirmations
                }
            )
            .navigationDestination(item: $secondaryPage) { detail in
                destinationView(for: detail, images: images, request: request)
            }
        } else {
        VStack(spacing: 0) {
            HStack(spacing: AgentFlowSpace.u1) {
                AgentFlowCircleIconButton(
                    systemName: "chevron.backward",
                    accessibilityLabel: "설정 닫기",
                    accessibilityIdentifier: "settings-close",
                    action: router.closeSettings
                )
                .keyboardShortcut("w", modifiers: .command)
                Text("설정")
                    .font(AgentFlowFont.title.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("settings-header-title")
            }
            .padding(.horizontal, AgentFlowSpace.u2)
            .frame(minHeight: AgentFlowLayout.phoneHeaderHeight)
            .background(palette.bg)

            HStack(spacing: AgentFlowSpace.u2) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: AgentFlowComponentSize.iconSm, weight: .medium))
                    .foregroundStyle(palette.fg3)
                    .accessibilityHidden(true)
                TextField("설정 검색", text: $query)
                    .font(AgentFlowFont.ui)
                    .textFieldStyle(.plain)
                    .foregroundStyle(palette.fg)
                    .autocorrectionDisabled()
                    #if os(iOS)
                    .textInputAutocapitalization(.never)
                    #endif
                    .padding(.vertical, AgentFlowSpace.u1)
                    .focused($searchFocused)
                    .submitLabel(.search)
                    .onSubmit {
                        if matches.count == 1, let first = matches.first { select(first) }
                    }
                    .accessibilityLabel("설정 검색")
                if !query.isEmpty {
                    Button {
                        query = ""
                        searchFocused = true
                    } label: {
                        Image(systemName: "xmark")
                            .font(.system(size: AgentFlowComponentSize.iconSm))
                            .foregroundStyle(palette.fg3)
                            .frame(minWidth: AgentFlowComponentSize.controlMd, minHeight: AgentFlowComponentSize.controlMd)
                            .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("검색어 지우기")
                }
            }
            .padding(.leading, AgentFlowSpace.u3)
            .padding(.trailing, query.isEmpty ? AgentFlowSpace.u3 : AgentFlowSpace.u1)
            .frame(maxWidth: .infinity, minHeight: AgentFlowComponentSize.composerButton)
            .background(palette.s1, in: Capsule(style: .continuous))
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u1)
            .padding(.bottom, AgentFlowSpace.u2)
            .background(palette.bg)

            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u6) {
                    if isSearching {
                        if matches.isEmpty {
                            NaraNote(
                                message: "검색 결과가 없습니다",
                                reason: "다른 설정 이름을 입력하세요.",
                                tone: .neutral,
                                actionTitle: "검색어 지우기",
                                onAction: { query = "" }
                            )
                        }
                        ForEach(DeskPreference.Group.allCases, id: \.self) { group in
                            let rows = matches.filter { $0.group == group }
                            if !rows.isEmpty {
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    Text(group.rawValue)
                                        .font(AgentFlowFont.xxs)
                                        .foregroundStyle(palette.fg3)
                                        .padding(.horizontal, AgentFlowSpace.u4)
                                        .accessibilityAddTraits(.isHeader)
                                    VStack(spacing: 0) {
                                        ForEach(rows) { item in
                                            settingsHubRow(
                                                title: item.title(utilityModelAvailable: images.utilityModelAvailable),
                                                subtitle: item.detail,
                                                symbolName: item.symbolName,
                                                updateDotLabel: item == .device ? deviceUpdateDotLabel : nil,
                                                palette: palette,
                                                action: { select(item) }
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    } else {
                        let workRows: [(String, String?, String, () -> Void)] = [
                            (DeskPreference.accounts.rawValue, images.settings?.roles?.orchestrator?.model ?? DeskPreference.accounts.detail, "sparkle", { select(.accounts) }),
                            images.parallelReviewAvailable ? (DeskPreference.codeReview.rawValue, DeskPreference.codeReview.detail, DeskPreference.codeReview.symbolName, { select(.codeReview) }) : nil,
                            (DeskPreference.approvedMemory.rawValue, DeskPreference.approvedMemory.detail, DeskPreference.approvedMemory.symbolName, { select(.approvedMemory) }),
                            (DeskPreference.personalDevice.rawValue, DeskPreference.personalDevice.detail, DeskPreference.personalDevice.symbolName, { select(.personalDevice) }),
                            (DeskPreference.images.title(utilityModelAvailable: images.utilityModelAvailable), DeskPreference.images.detail, DeskPreference.images.symbolName, { select(.images) }),
                            ("권한과 안전", DeskPreference.permissions.detail, "checkmark.shield", { select(.permissions) }),
                            (DeskPreference.bots.rawValue, DeskPreference.bots.detail, DeskPreference.bots.symbolName, { select(.bots) }),
                            ("작업 흐름과 에이전트", DeskPreference.flow.detail, "slider.horizontal.2.square.on.square", { select(.flow) }),
                            (DeskPreference.usage.rawValue, DeskPreference.usage.detail, DeskPreference.usage.symbolName, { select(.usage) })
                        ].compactMap { $0 }
                        settingsHubGroup(
                            "나",
                            rows: [
                                ("화면과 언어", currentAppearanceSummary, "slider.horizontal.3", { select(.general) }),
                                ("알림 · 말하기", DeskPreference.notifications.detail, "bell", { select(.notifications) }),
                                (DeskPreference.privacy.rawValue, DeskPreference.privacy.detail, DeskPreference.privacy.symbolName, { select(.privacy) }),
                                (DeskPreference.shortcuts.rawValue, DeskPreference.shortcuts.detail, DeskPreference.shortcuts.symbolName, { select(.shortcuts) })
                            ],
                            palette: palette
                        )
                        settingsHubGroup(
                            "일하기",
                            rows: workRows,
                            palette: palette
                        )
                        settingsHubGroup(
                            "연결",
                            rows: [
                                ("서비스 연결", DeskPreference.connectors.detail, "link", { select(.connectors) }),
                                ("기기", connection.state.activeProfile?.label ?? DeskPreference.device.detail, "desktopcomputer", { select(.device) })
                            ],
                            palette: palette
                        )
                        settingsHubGroup(
                            "기타",
                            rows: [
                                ("이 서버", connection.state.activeProfile == nil ? "연결 안 됨" : "연결됨", "server.rack", { select(.diagnostics) }),
                                (DeskPreference.about.rawValue, DeskPreference.about.detail, DeskPreference.about.symbolName, { select(.about) })
                            ],
                            palette: palette
                        )
                    }
                }
                .padding(.top, AgentFlowSpace.u2)
                .padding(.bottom, AgentFlowSpace.u6)
            }
            .scrollDismissesKeyboard(.interactively)
        }
        .screenBackground(palette)
        .navigationBarBackButtonHidden()
        #if os(iOS)
        .toolbar(.hidden, for: .navigationBar)
        #endif
        .navigationDestination(item: $page) { detail in
            destinationView(for: detail, images: images, request: request)
        }
        .onChange(of: request, initial: true) { _, next in loadModels(for: next) }
        }
    }

    @ViewBuilder
    private func destinationView(
        for detail: DeskPreference,
        images: ImagePreferences,
        request: SettingsModelLoader.Request
    ) -> some View {
        if detail == .connectors {
            UnifiedConnectionsView(
                connection: settings.connection,
                bots: settings.bots,
                fallbackInstalls: settings.mcpInstalls,
                fallbackConnectors: settings.connectors,
                fallbackError: settings.connectorsError,
                onBack: {
                    if initialPage == .connectors {
                        router.closeSettings()
                    } else {
                        page = nil
                    }
                },
                onOpenDevices: {
                    SettingsHubDetailNavigation.select(
                        .device,
                        initialPage: initialPage,
                        page: &page,
                        secondaryPage: &secondaryPage
                    )
                },
                onOpenApprovals: {
                    router.confirmationsPath.removeAll()
                    router.selectedTab = .confirmations
                }
            )
        } else {
            settings.focused(
                on: detail,
                router: router,
                images: images,
                isOnline: isOnline,
                onSelectPage: { next in
                    SettingsHubDetailNavigation.select(
                        next,
                        initialPage: initialPage,
                        page: &page,
                        secondaryPage: &secondaryPage
                    )
                }
            )
            .navigationBarBackButtonHidden(false)
            .toolbar { SettingsCloseAction(close: router.closeSettings) }
            .onChange(of: request, initial: true) { _, next in loadModels(for: next) }
            .onKeyPress(.escape) {
                SettingsHubDetailNavigation.dismiss(
                    initialPage: initialPage,
                    page: &page,
                    secondaryPage: &secondaryPage
                )
                return .handled
            }
        }
    }

    private func loadModels(for request: SettingsModelLoader.Request) {
        let connection = settings.connection
        loader.start(request, connection: connection) {
            guard let client = connection.state.workspace else { throw DomainError.noActiveProfile }
            return try await client.modelSettings()
        }
    }

    private var currentAppearanceSummary: String {
        switch UserDefaults.standard.string(forKey: "desk.appearance") {
        case "light": return "밝은 화면 · 한국어"
        case "dark": return "어두운 화면 · 한국어"
        default: return "시스템 · 한국어"
        }
    }

    private func settingsHubGroup(
        _ title: String,
        rows: [(String, String?, String, () -> Void)],
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            Text(title)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .padding(.horizontal, AgentFlowSpace.u4)
                .accessibilityAddTraits(.isHeader)
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                    let updateDotLabel = row.0 == "기기" ? deviceUpdateDotLabel : nil
                    settingsHubRow(
                        title: row.0,
                        subtitle: row.1,
                        symbolName: row.2,
                        updateDotLabel: updateDotLabel,
                        palette: palette,
                        action: row.3
                    )
                }
            }
        }
    }

    private func settingsHubRow(
        title: String,
        subtitle: String?,
        symbolName: String,
        updateDotLabel: String? = nil,
        palette: AgentFlowPalette,
        action: @escaping () -> Void
    ) -> some View {
        let cleanSubtitle = subtitle?.trimmingCharacters(in: .whitespacesAndNewlines)
        return Button(action: action) {
            HStack(spacing: AgentFlowSpace.u3) {
                Image(systemName: symbolName)
                    .font(.system(size: AgentFlowComponentSize.iconLg, weight: .regular))
                    .foregroundStyle(palette.fg3)
                    .frame(width: AgentFlowComponentSize.iconLg, height: AgentFlowComponentSize.iconLg)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                    Text(title)
                        .font(AgentFlowFont.ui.weight(.regular))
                        .foregroundStyle(palette.fg2)
                        .multilineTextAlignment(.leading)
                        .lineLimit(2)
                    if let cleanSubtitle, !cleanSubtitle.isEmpty {
                        Text(cleanSubtitle)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .multilineTextAlignment(.leading)
                            .lineLimit(2)
                            .truncationMode(.tail)
                    }
                }
                Spacer(minLength: 0)
                if let updateDotLabel {
                    NaraUpdateNoticeDot(
                        label: updateDotLabel,
                        identifier: "settings-hub-device-update-dot"
                    )
                }
            }
            .padding(.leading, AgentFlowSpace.u6)
            .padding(.trailing, AgentFlowSpace.u4)
            .padding(.vertical, AgentFlowSpace.u2)
            .frame(maxWidth: .infinity, minHeight: cleanSubtitle?.isEmpty == false ? 56 : AgentFlowComponentSize.controlLg, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func select(_ item: DeskPreference) {
        if item == .usage { router.isUsagePresented = true }
        else { page = item }
    }
}

struct PreferenceControls: View {
    @Environment(\.locale) private var locale
    @Environment(\.colorScheme) private var colorScheme
    let page: DeskPreference
    let connection: ConnectionStore
    let failover: AccountFailoverStore?
    let router: AppRouter
    let images: ImagePreferences
    var isOnline: Bool = true
    let onSelectPage: ((DeskPreference) -> Void)?
    var title: String { page.title(utilityModelAvailable: images.utilityModelAvailable) }
    @AppStorage("desk.appearance") private var appearance = "system"
    @AppStorage("home.showSuggestions") private var suggestions = true
    @AppStorage("desk.accountsSubTab") private var accountsSubTab = "accounts"

    private func roleName(_ option: WorkspaceClient.ModelSettings.UtilityOptions?) -> String {
        let parts = [option?.provider, option?.model].compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }
        let label = parts.filter { !$0.isEmpty }.joined(separator: " · ")
        return label.isEmpty ? "지정 안 됨" : label
    }

    @ViewBuilder var body: some View {
        switch page {
        case .general:
            NaraForm(
                summaryLine: "예시를 선택하면 입력창에만 채워지고 보내기 전까지 전송되지 않습니다.",
                saveTitle: nil
            ) {
                NaraFormRow(label: "테마") {
                    Picker("테마", selection: $appearance) {
                        Text("시스템").tag("system")
                        Text("밝게").tag("light")
                        Text("어둡게").tag("dark")
                    }
                    .pickerStyle(.segmented)
                }
                NaraFormRow(label: "표시 언어") {
                    Text("한국어")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(.secondary)
                }
                NaraFormRow(label: "후속 제안 표시") {
                    Toggle("후속 제안 표시", isOn: $suggestions)
                        .labelsHidden()
                }
            }
        case .accounts:
            Picker("모델 및 계정 탭", selection: $accountsSubTab) {
                Text("연결 계정").tag("accounts")
                Text("CLI 업데이트").tag("cli-updates")
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("ios-models-subtab-picker")
            if accountsSubTab == "cli-updates" {
                ProviderCliUpdateReadOnlySection(connection: connection, isOnline: isOnline)
            } else {
                SectionHeading(text: "역할별 기본 모델")
                if let roles = images.settings?.roles {
                    KeyValueCard(rows: [
                        ("총괄", roleName(roles.orchestrator)),
                        ("프로젝트 매니저", roleName(roles.pm))
                    ])
                    Text("기본 모델은 연결된 컴퓨터에서 변경할 수 있습니다.").font(.footnote)
                } else if let failure = images.failure {
                    EmptyStateCard(title: "기본 모델을 불러올 수 없습니다", detail: failure, actionTitle: "다시 시도", action: images.retry)
                } else if images.settings == nil {
                    ProgressView("기본 모델 읽는 중")
                } else {
                    Text("역할별 모델 정보가 없습니다.")
                }
                if let failover {
                    AccountFailoverSettingsContainer(
                        store: failover,
                        hostName: connection.state.activeProfile?.label,
                        canEditWorkspace: connection.state.canEditWorkspace,
                        managementHost: connection.state.activeProfile
                    )
                }
            }
        case .notifications:
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            Button("알림 내역") { router.push(.notifications) }
            Text("음성 입력은 대화 입력창의 마이크에서 시작합니다. 마이크와 음성 인식 권한은 기기 설정에서 바꿀 수 있습니다.")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
            Text(VoiceProcessingLocationNotice.text(for: locale))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("settings-voice-processing-location")
            Text(VoiceProcessingLocationNotice.deviceStatusNote(for: locale))
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("settings-voice-device-status")
        case .privacy:
            SettingsPrivacyView(connection: connection, router: router)
        case .shortcuts:
            KeyValueCard(rows: [("전체 검색", "⌘ K"), ("검색 결과가 한 개일 때 선택", "Return"), ("검색 닫기", "Esc")])
        case .images:
            images
            ImageEnginesSectionView(connection: connection).id(DirectoryScope(connection.state))
        case .permissions:
            PermissionLimitsSettingsSection(
                connection: connection,
                onOpenUsage: { router.isUsagePresented = true }
            )
            Button("모바일 권한 확인") { router.push(.capabilities) }
            Button("프로젝트와 새 세션 기본값") { router.projectsPath.removeAll(); router.selectedTab = .projects }
        case .bots:
            DirectoryLink(title: "내 봇", detail: "봇 목록에서 대화를 엽니다.", button: "목록 열기") {
                router.botsPath.removeAll()
                router.selectedTab = .bots
            }
            Divider()
            SectionHeading(text: "전체 봇")
            DirectoryLink(title: "봇 템플릿", detail: "봇의 용도와 필요한 연결을 미리 봅니다.", button: "봇 고르기") {
                router.push(.botCatalog)
            }
            Divider()
            DirectoryLink(title: "자동화 관리", detail: "등록된 일정과 실행 여부를 확인합니다.", button: "일정 관리") {
                router.pendingScheduleRoutineId = nil
                router.push(.schedules)
            }
        case .device:
            let installed = InstalledAppIdentity.current()
            Button {
                accountsSubTab = "cli-updates"
                onSelectPage?(.accounts)
            } label: {
                NavRowLabel(
                    title: "CLI 업데이트 · 도구별 버전 보기",
                    subtitle: "설정 → 프로바이더와 계정 → CLI 업데이트에서 도구별 버전을 확인합니다"
                )
                .agentFlowCard()
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("settings-device-open-cli-updates")
            Button {
                router.push(.appUpdates)
            } label: {
                NavRowLabel(
                    title: "앱 업데이트",
                    subtitle: "현재 v\(installed.version) · \(installed.channel.displayName) 안내"
                )
                .agentFlowCard()
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("settings-device-app-updates")
            Text("앱 업데이트는 이 기기에 설치한 배포 경로(\(installed.channel.displayName))에서 확인하세요.").font(.footnote)
        case .flow, .diagnostics, .usage, .connectors, .about, .codeReview, .approvedMemory, .personalDevice:
            EmptyView()
        }
    }
}

struct PermissionLimitsSettingsSection: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    let onOpenUsage: () -> Void
    @State private var limits: WorkspaceClient.PermissionLimitsSettings?
    @State private var isLoading = false
    @State private var loadError: String?
    @State private var retryNonce = 0

    private var loadKey: String {
        "\(connection.state.activeProfile?.id ?? "offline")|\(connection.state.pairedGeneration)|\(retryNonce)"
    }

    private func autonomyLabel(_ raw: String?) -> String {
        guard let raw, !raw.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return "확인할 수 없음"
        }
        return UserFacingCopy.sessionAutonomyLabelKo(raw) ?? "확인할 수 없음"
    }

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "권한 상한")
            if connection.state.activeProfile == nil {
                Text("호스트에 연결하면 권한 상한을 확인할 수 있어요.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            } else if isLoading && limits == nil {
                ProgressView("권한 상한 읽는 중")
            } else if let loadError {
                NaraNote(
                    message: "권한 상한을 불러오지 못했어요",
                    reason: loadError,
                    tone: .failed,
                    actionTitle: NaraCopy.retryAction,
                    actionIdentifier: "settings-permission-limits-retry",
                    onAction: { retryNonce += 1 }
                )
            } else if let limits {
                KeyValueCard(rows: [
                    ("직접 실행 상한", autonomyLabel(limits.ownerCap)),
                    ("자동·위임 상한", autonomyLabel(limits.unattendedCap)),
                    ("새 대화 기본 권한", autonomyLabel(limits.defaultAutonomy))
                ])
                .accessibilityIdentifier("settings-permission-limits-card")
                Text("권한 상한 변경은 연결된 컴퓨터에서만 할 수 있어요.")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Button {
                onOpenUsage()
            } label: {
                NavRowLabel(
                    title: "사용량 · 예산 한도",
                    subtitle: "일일 알림 한도와 사용량 확인"
                )
                .agentFlowCard()
            }
            .buttonStyle(TactileCardButtonStyle())
            .accessibilityIdentifier("settings-permission-usage-limits")
        }
        .accessibilityIdentifier("settings-permission-limits-section")
        .task(id: loadKey) {
            guard let workspace = connection.state.workspace,
                  connection.state.activeProfile != nil,
                  !connection.state.requiresRepair else {
                limits = nil
                loadError = nil
                isLoading = false
                return
            }
            isLoading = true
            loadError = nil
            do {
                let fetched = try await workspace.fetchPermissionLimitsSettings()
                guard !Task.isCancelled else { return }
                limits = fetched
                isLoading = false
            } catch is CancellationError {
                return
            } catch {
                guard !Task.isCancelled else { return }
                loadError = UserFacingCopy.errorMessageKo(error)
                isLoading = false
            }
        }
    }
}

struct ImagePreferences: View {
    @Environment(\.providerDirectory) private var providers
    let settings: WorkspaceClient.ModelSettings?
    let failure: String?
    let retry: () -> Void

    init(outcome: SettingsModelLoader.Outcome?, retry: @escaping () -> Void) {
        switch outcome {
        case .loaded(let value): (settings, failure) = (value, nil)
        case .failed(let message): (settings, failure) = (nil, message)
        case nil: (settings, failure) = (nil, nil)
        }
        self.retry = retry
    }

    var utilityModelAvailable: Bool { settings?.utilityModelAvailable == true }
    var parallelReviewAvailable: Bool { settings?.parallelReviewAvailable == true }

    var body: some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if let failure {
                EmptyStateCard(title: "모델 설정을 불러오지 못했습니다", detail: failure, actionTitle: "다시 시도", action: retry)
            } else if let settings {
                KeyValueCard(rows: [
                    ("이미지 엔진", settings.imageGeneration?.engine ?? "정보 없음"),
                    ("기본 크기", settings.imageGeneration?.defaultSize ?? "정보 없음"),
                    ("품질", settings.imageGeneration?.quality ?? "정보 없음"),
                    ("일일 한도", settings.imageGeneration?.dailyCap.map { "\($0)장" } ?? "정보 없음")
                ])
                if utilityModelAvailable {
                    KeyValueCard(rows: [
                        ("보조 모델 제공자", settings.utilityModel?.provider.map { providers.name(for: $0) } ?? "정보 없음"),
                        ("보조 모델", settings.utilityModel?.model ?? "지정 안 됨")
                    ])
                }
                Text("이 설정은 데스크톱에서 변경합니다.").font(.footnote)
            } else { ProgressView() }
        }
    }
}
