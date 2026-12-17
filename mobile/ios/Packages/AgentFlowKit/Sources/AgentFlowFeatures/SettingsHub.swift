import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

enum DeskPreference: String, CaseIterable, Identifiable {
    case general = "일반"
    case notifications = "알림과 음성"
    case shortcuts = "단축키"
    case accounts = "모델과 계정"
    case codeReview = "코드 리뷰"
    case approvedMemory = "승인한 기억"
    case images = "이미지 생성"
    case permissions = "권한과 프로젝트"
    case bots = "봇 관리"
    case connectors = "MCP와 소셜 연결"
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
        case .general, .notifications, .shortcuts: .personal
        case .accounts, .codeReview, .approvedMemory, .images, .permissions, .bots, .connectors, .flow: .workspace
        case .usage, .device, .diagnostics, .about: .system
        }
    }

    var detail: String {
        switch self {
        case .general: "테마 · 표시 언어 · 후속 제안"
        case .notifications: "알림 권한 · 조용한 시간 · 음성 입력"
        case .shortcuts: "키보드로 검색하고 닫기"
        case .accounts: "역할별 기본 모델 · 구독 · 계정 추가 · 대체 계정"
        case .codeReview: "병렬 리뷰 · 리뷰어 슬롯 · 정족수 · 대체 순서"
        case .approvedMemory: "다음 대화 지속 기억 · 원문 확인 · 철회 · 감사 기록"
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
            return query.isEmpty || "\(item.group.rawValue) \(item.title(utilityModelAvailable: utilityModelAvailable)) \(item.detail)".localizedStandardContains(query)
        }
    }
}

struct SettingsHub: View {
    let settings: SettingsView
    let router: AppRouter
    @State private var query = ""
    @State private var page: DeskPreference?
    @State private var models: WorkspaceClient.ModelSettings?
    @State private var failure: String?
    @State private var retry = 0
    @State private var loadedRequest: ModelRequest?
    @Environment(\.colorScheme) private var scheme
    @Environment(\.scenePhase) private var scenePhase

    private struct ModelRequest: Equatable {
        let session: WorkspaceRequest
        let profile: RemoteHostProfile?
        let instanceId: String?
        let healthy: Bool?
        let retry: Int
    }

    var body: some View {
        let connection = settings.connection
        let state = connection.state
        let request = ModelRequest(
            session: WorkspaceRequest(state),
            profile: state.requiresRepair || scenePhase == .background ? nil : state.activeProfile,
            instanceId: state.health?.instanceId, healthy: state.health?.ok, retry: retry
        )
        let images = ImagePreferences(
            settings: loadedRequest == request ? models : nil,
            failure: loadedRequest == request ? failure : nil,
            retry: { retry += 1 }
        )
        let matches = DeskPreference.matches(
            query,
            utilityModelAvailable: images.utilityModelAvailable,
            parallelReviewAvailable: images.parallelReviewAvailable
        )
        let palette = AgentFlowPalette.resolved(for: scheme)
        Group {
            if let page {
                settings.focused(
                    on: page,
                    router: router,
                    images: images,
                    onSelectPage: { self.page = $0 }
                )
                    .safeAreaInset(edge: .top, alignment: .leading, spacing: 0) {
                        Button { self.page = nil } label: {
                            Label("설정 목록", systemImage: "chevron.left").frame(minHeight: 44)
                        }
                        .padding(.horizontal)
                        .keyboardShortcut(.cancelAction)
                    }
            } else {
                ScrollView {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        WorkspaceSearchField(text: $query, prompt: "설정 찾기") {
                            if matches.count == 1, let first = matches.first { select(first) }
                        }
                        if matches.isEmpty {
                            EmptyStateCard(title: "검색 결과가 없습니다", detail: "다른 설정 이름을 입력하세요.", actionTitle: "검색어 지우기") { query = "" }
                        }
                        ForEach(DeskPreference.Group.allCases, id: \.self) { group in
                            let rows = matches.filter { $0.group == group }
                            if !rows.isEmpty {
                                SectionHeading(text: group.rawValue)
                                VStack(spacing: 0) {
                                    ForEach(rows) { item in
                                        Button { select(item) } label: {
                                            NavRowLabel(title: item.title(utilityModelAvailable: images.utilityModelAvailable), subtitle: item.detail)
                                        }
                                        .buttonStyle(TactileCardButtonStyle())
                                        if item != rows.last { Divider() }
                                    }
                                }
                                .agentFlowCard()
                            }
                        }
                    }.padding(AgentFlowSpace.u4).padding(.bottom, AgentFlowLayout.scrollBottomClearance)
                }
                .scrollDismissesKeyboard(.interactively)
                .navigationTitle("설정")
                .screenBackground(palette)
            }
        }
        .task(id: request) {
            models = nil
            failure = nil
            loadedRequest = request
            do {
                guard request.profile != nil, let client = state.workspace else { throw DomainError.noActiveProfile }
                let result = try await client.modelSettings()
                guard request.session.accepts(connection) else { return }
                models = result
            } catch {
                guard request.session.accepts(connection, error: error) else { return }
                failure = (error as? DomainError)?.userFacingMessageKo ?? "Desk 연결을 확인하세요."
            }
        }
    }

    private func select(_ item: DeskPreference) {
        if item == .usage { router.push(.usage) }
        else { page = item }
    }
}

struct PreferenceControls: View {
    let page: DeskPreference
    let connection: ConnectionStore
    let failover: AccountFailoverStore?
    let router: AppRouter
    let images: ImagePreferences
    let onSelectPage: ((DeskPreference) -> Void)?
    var title: String { page.title(utilityModelAvailable: images.utilityModelAvailable) }
    @AppStorage("desk.appearance") private var appearance = "system"
    @AppStorage("home.showSuggestions") private var suggestions = true
    @State private var adding = false

    private func modelLabel(_ value: WorkspaceClient.ModelSettings.UtilityOptions?) -> String {
        let parts = [value?.provider, value?.model].compactMap { $0 }.filter { !$0.isEmpty }
        return parts.isEmpty ? "정보 없음" : parts.joined(separator: " · ")
    }

    @ViewBuilder var body: some View {
        switch page {
        case .general:
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Picker("테마", selection: $appearance) {
                    Text("시스템").tag("system")
                    Text("밝게").tag("light")
                    Text("어둡게").tag("dark")
                }.pickerStyle(.segmented)
                LabeledContent("표시 언어", value: "한국어")
                Toggle("후속 제안 표시", isOn: $suggestions)
                Text("예시를 선택하면 입력창에만 채워지고 보내기 전까지 전송되지 않습니다.").font(.footnote).foregroundStyle(.secondary)
            }.padding().agentFlowCard()
        case .accounts:
            SectionHeading(text: "역할별 기본 모델")
            if let failure = images.failure {
                EmptyStateCard(title: "기본 모델을 확인할 수 없습니다", detail: failure, actionTitle: "다시 시도", action: images.retry)
            } else if let settings = images.settings {
                KeyValueCard(rows: [
                    ("총괄", modelLabel(settings.roles?.orchestrator)),
                    ("프로젝트 매니저", modelLabel(settings.roles?.pm))
                ])
                Text("총괄은 홈에서 여러 프로젝트를 조율하고 프로젝트 매니저는 프로젝트별 계획과 작업을 맡습니다. 기본 모델은 데스크톱에서 변경하세요.")
                    .font(.footnote).foregroundStyle(.secondary)
            } else {
                ProgressView()
            }
            if let failover {
                SectionHeading(text: "계정")
                if failover.state.hasLoadedSnapshot && failover.state.snapshot.accounts.isEmpty {
                    Text("등록된 계정이 없습니다.")
                }
                ForEach(failover.state.snapshot.accounts) { account in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text(account.displayLabel).font(.headline)
                        Text([account.provider.displayName, account.isSubscriptionCli ? "구독" : nil, account.enabled ? "사용 중" : "꺼짐"].compactMap { $0 }.joined(separator: " · "))
                            .font(.footnote).foregroundStyle(.secondary)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityElement(children: .combine)
                }
            }
            if let onSelectPage {
                DirectoryLink(title: DeskPreference.images.title(utilityModelAvailable: images.utilityModelAvailable), detail: images.utilityModelAvailable ? "생성 및 요약에 사용할 모델" : "이미지 생성 엔진과 품질", button: "모델 설정") { onSelectPage(.images) }
            }
            DirectoryLink(title: "계정 관리", detail: "구독 한도와 비용", button: "내 사용량") { router.push(.usage) }
            if let failover {
                Button { adding = true } label: { Label("계정 추가", systemImage: "plus").frame(minHeight: 44) }
                    .disabled(!connection.state.canEditWorkspace)
                    .sheet(isPresented: $adding) { AddAccountSheet(connection: connection, store: failover) }
            }
            if !connection.state.canEditWorkspace { Text("계정 추가에는 쓰기 권한이 있는 연결이 필요합니다.") }
        case .notifications:
            Button("알림 내역") { router.push(.notifications) }
            Text("음성 입력은 대화 입력창의 마이크에서 시작합니다. 마이크와 음성 인식 권한은 기기 설정에서 바꿀 수 있습니다.").font(.footnote)
        case .shortcuts:
            KeyValueCard(rows: [("홈에서 전체 검색", "⌘ K"), ("검색 결과가 한 개일 때 선택", "Return"), ("검색 닫기", "Esc")])
        case .images:
            images
        case .permissions:
            Button("모바일 권한 확인") { router.push(.capabilities) }
            Button("프로젝트와 새 세션 기본값") { router.projectsPath.removeAll(); router.selectedTab = .projects }
        case .bots:
            Button("봇 목록 열기") { router.botsPath.removeAll(); router.selectedTab = .bots }
            Button("봇 카탈로그") { router.push(.botCatalog) }
        case .device:
            let installed = InstalledAppIdentity.current()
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
        case .flow, .diagnostics, .usage, .connectors, .about, .codeReview, .approvedMemory:
            EmptyView()
        }
    }
}

private struct AddAccountSheet: View {
    let connection: ConnectionStore
    let store: AccountFailoverStore
    @Environment(\.dismiss) private var dismiss
    @State private var action = WorkspaceAction()
    @State private var label = ""
    @State private var provider = AccountFailoverProvider.codex

    var body: some View {
        NavigationStack {
            Form {
                Picker("제공자", selection: $provider) {
                    ForEach(AccountFailoverProvider.allCases) { Text($0.displayName).tag($0) }
                }
                TextField("계정 표시 이름", text: $label)
                Text("비활성 구독 계정을 만듭니다. 연결된 Desk에서 로그인하고 활성화하세요. 비밀번호나 키를 입력하지 마세요.")
                if let failure = action.failure { RefusalNoticeBanner(title: "계정을 확인하지 못했습니다", detail: failure) }
            }
            .disabled(action.busy)
            .navigationTitle("계정 추가")
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("취소") { dismiss() }.disabled(action.busy) }
                ToolbarItem(placement: .confirmationAction) {
                    let name = label.trimmingCharacters(in: .whitespacesAndNewlines)
                    Button("추가") {
                        let choice = provider
                        action.run(connection) { try await $0.addAccount(choice, label: name) } success: {
                            store.send(.load)
                            dismiss()
                        }
                    }.disabled(name.isEmpty || !connection.state.canEditWorkspace || action.busy)
                }
            }
            .interactiveDismissDisabled(action.busy)
            .onChange(of: connection.state.activeProfile?.id) { _, _ in dismiss() }
        }
    }
}

struct ImagePreferences: View {
    let settings: WorkspaceClient.ModelSettings?
    let failure: String?
    let retry: () -> Void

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
                        ("보조 모델 제공자", settings.utilityModel?.provider ?? "정보 없음"),
                        ("보조 모델", settings.utilityModel?.model ?? "지정 안 됨")
                    ])
                }
                Text("이 설정은 데스크톱에서 변경합니다.").font(.footnote)
            } else { ProgressView() }
        }
    }
}
