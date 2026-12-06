import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI
#if canImport(LocalAuthentication)
import LocalAuthentication
#endif

/// 설정. Only settings that exist as real behaviour are shown; desktop-only ones stay visible but locked.
public struct SettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let connection: ConnectionStore
    private let accountFailover: AccountFailoverStore?
    private let mcpInstalls: [McpInstallSummary]
    private let connectors: [ConnectorHealthSummary]
    private let connectorsError: String?
    private let onOpenQa: (() -> Void)?
    private let onOpenHealthStudio: (() -> Void)?
    private let onOpenUsage: () -> Void
    private let onOpenIncidents: () -> Void
    private let onOpenCapabilities: () -> Void
    private let onOpenResultCodes: () -> Void
    private let onOpenDesignReference: (DesignReference) -> Void
    private let onPair: () -> Void
    @State private var notificationsAuthorized: Bool?
    @State private var faceIdAvailable = false
    @State private var confirmingDisconnect = false
    @AppStorage(DevicePreferences.readAloudKey) private var readAloud = false
    @AppStorage(DevicePreferences.quietEnabledKey) private var quietEnabled = true
    @AppStorage(DevicePreferences.quietStartKey) private var quietStart = QuietHours.defaultStartMinute
    @AppStorage(DevicePreferences.quietEndKey) private var quietEnd = QuietHours.defaultEndMinute
    @State private var editingQuietHours = false
    @State private var diagnosticsExpanded = false

    public init(
        connection: ConnectionStore,
        accountFailover: AccountFailoverStore? = nil,
        mcpInstalls: [McpInstallSummary] = [],
        connectors: [ConnectorHealthSummary] = [],
        connectorsError: String? = nil,
        onOpenQa: (() -> Void)? = nil,
        onOpenHealthStudio: (() -> Void)? = nil,
        onOpenUsage: @escaping () -> Void,
        onOpenIncidents: @escaping () -> Void,
        onOpenCapabilities: @escaping () -> Void,
        onOpenResultCodes: @escaping () -> Void,
        onOpenDesignReference: @escaping (DesignReference) -> Void,
        onPair: @escaping () -> Void
    ) {
        self.connection = connection
        self.accountFailover = accountFailover
        self.mcpInstalls = mcpInstalls
        self.connectors = connectors
        self.connectorsError = connectorsError
        self.onOpenQa = onOpenQa
        self.onOpenHealthStudio = onOpenHealthStudio
        self.onOpenUsage = onOpenUsage
        self.onOpenIncidents = onOpenIncidents
        self.onOpenCapabilities = onOpenCapabilities
        self.onOpenResultCodes = onOpenResultCodes
        self.onOpenDesignReference = onOpenDesignReference
        self.onPair = onPair
    }

    /// 등록됨 only when the Desk itself reports this phone's key as registered.
    static func biometricKeyLabel(faceIdAvailable: Bool, registered: Bool?) -> String {
        guard faceIdAvailable else { return "사용 불가" }
        switch registered {
        case true?: return "등록됨"
        case false?: return "등록 안 됨"
        case nil: return "확인 중"
        }
    }

    private static let desktopOnly: [(name: String, icon: String)] = [
        ("프로바이더와 모델", "bubble.left.and.bubble.right"),
        ("확인 기준 기본값", "shield"),
        ("이미지 생성", "paintbrush"),
        ("네트워크 접근", "qrcode"),
        ("개발 설정", "gearshape"),
        ("단축키", "keyboard")
    ]

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = connection.state
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                SectionHeading(text: "이 기기")
                group([
                    AnyView(valueRow("알림", detail: "결정이 기다릴 때만 보냅니다", value: notificationsAuthorized.map { $0 ? "허용됨" : "꺼짐" } ?? "확인 중", tone: notificationsAuthorized == true ? .done : nil, palette: palette)),
                    AnyView(valueRow("Face ID", detail: "결제·영구 삭제 승인과 정지 해제에 필요합니다", value: Self.biometricKeyLabel(faceIdAvailable: faceIdAvailable, registered: state.currentDeviceBiometricKeyRegistered), tone: (faceIdAvailable && state.currentDeviceBiometricKeyRegistered == true) ? .done : nil, palette: palette)),
                    AnyView(
                        Toggle(isOn: $readAloud) {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("읽어 주기").font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                                Text("턴이 끝나면 마지막 메시지를 읽습니다").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                            }
                        }
                        .tint(palette.ember)
                        .frame(minHeight: 52)
                        .accessibilityIdentifier("read-aloud-toggle")
                    ),
                    AnyView(
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text("조용한 시간").font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                                Button { editingQuietHours = true } label: {
                                    Text(QuietHours(startMinute: quietStart, endMinute: quietEnd).summary)
                                        .font(AgentFlowFont.monoSmall)
                                        .foregroundStyle(palette.fg3)
                                        .frame(minHeight: 28, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityLabel("조용한 시간 범위 바꾸기")
                                .accessibilityIdentifier("quiet-hours-row")
                            }
                            Spacer(minLength: 0)
                            Toggle("조용한 시간", isOn: $quietEnabled)
                                .labelsHidden()
                                .tint(palette.ember)
                        }
                        .frame(minHeight: 52)
                    )
                ], palette: palette)

                SectionHeading(text: "연결")
                if let profile = state.activeProfile {
                    group([
                        AnyView(valueRow("호스트", detail: profile.label, value: connectionStatus(state), tone: state.health?.ok == true ? .done : nil, palette: palette)),
                        AnyView(valueRow("권한 범위", detail: nil, value: profile.scope.localizedLabelKo, palette: palette))
                    ], palette: palette)
                    DeviceListSection(connection: connection)
                    Button("연결 해제") { confirmingDisconnect = true }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    Text("이 기기를 데스크톱에서 떼어 냅니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                } else {
                    EmptyStateCard(title: "연결된 Desk가 없습니다", detail: "기기를 연결하면 호스트와 권한이 여기에 나옵니다.", actionTitle: "기기 연결", action: onPair)
                }

                if state.activeProfile != nil, let accountFailover {
                    AccountFailoverSettingsContainer(store: accountFailover)
                }

                SectionHeading(text: "보기")
                if let onOpenQa {
                    navRow("모바일 QA", subtitle: "요청 조회·승인·플랫폼별 결과", action: onOpenQa, palette: palette)
                }
                if let onOpenHealthStudio {
                    navRow("봇·스킬 운영 점검", subtitle: "실행 상태, 문제 재현, 스킬 자동 개선", action: onOpenHealthStudio, palette: palette)
                        .accessibilityIdentifier("settings-open-health-studio")
                }
                navRow("사용량", subtitle: "읽기 전용", action: onOpenUsage, palette: palette)
                navRow("장애 접수", subtitle: "초안 읽기", action: onOpenIncidents, palette: palette)
                navRow("모바일 능력 경계", subtitle: "Face ID가 붙으면 열리는 것과 막힌 것", action: onOpenCapabilities, palette: palette)

                if !mcpInstalls.isEmpty {
                    SectionHeading(text: "연결된 MCP 서버 (읽기 전용)")
                    group(mcpInstalls.map { install in
                        AnyView(
                            valueRow(
                                install.titleKo,
                                detail: "\(install.transport) · \(install.pinnedVersion)",
                                value: install.enabled ? install.healthLabelKo : "비활성",
                                palette: palette
                            )
                        )
                    }, palette: palette)
                    Text("새 MCP 설치와 자격 증명 관리는 데스크톱에서만 가능합니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }

                // CH-6: Read-only Connector Health list (Slack/Telegram/Discord/Gmail/Social)
                SectionHeading(text: UserFacingCopy.connectorHealthTitle)
                if !connectors.isEmpty {
                    group(connectors.map { connector in
                        AnyView(connectorHealthRow(connector, palette: palette))
                    }, palette: palette)
                } else if let connectorsError, !connectorsError.isEmpty {
                    InlineNotice(
                        tone: .idle,
                        icon: "desktopcomputer",
                        title: UserFacingCopy.connectorDesktopOnlyNotice,
                        detail: connectorsError
                    )
                } else {
                    EmptyStateCard(
                        title: "연결된 외부 채널이 없습니다",
                        detail: "Slack·Telegram·Discord·Gmail·소셜 계정을 데스크톱에서 연결하면 상태가 여기에 표시됩니다."
                    )
                }
                Text(UserFacingCopy.connectorDesktopOnlyNotice)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .accessibilityIdentifier("settings-connectors-desktop-only-notice")

                SectionHeading(text: "데스크톱에서만")
                group(Self.desktopOnly.map { item in
                    AnyView(
                        HStack(spacing: AgentFlowSpace.u3) {
                            Image(systemName: item.icon)
                                .font(.system(size: 14, weight: .medium))
                                .foregroundStyle(palette.fg4)
                                .frame(width: 18)
                            Text(item.name).font(AgentFlowFont.ui).foregroundStyle(palette.fg4)
                            Spacer(minLength: 0)
                            Image(systemName: "lock").font(.system(size: 13)).foregroundStyle(palette.fg4)
                        }
                        .frame(minHeight: 44)
                        .accessibilityLabel("\(item.name), 데스크톱에서만 바꿀 수 있습니다")
                    )
                }, palette: palette)
                Text("기기를 바꾸는 설정이라 모바일에서는 잠가 둡니다.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)

                DisclosureGroup(isExpanded: $diagnosticsExpanded) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        if let profile = state.activeProfile {
                            KeyValueCard(rows: [
                                ("권한 원문", profile.scope.rawValue),
                                ("전송 경로", profile.transport.displayLabel)
                            ])
                        }
                        navRow("결과 코드", subtitle: "종료 코드 0·1·2·3·4·75·78 안내", action: onOpenResultCodes, palette: palette)
                        ForEach([DesignReference.statusBadges, .botCharacters, .workingCard, .tabNavigation, .tokens], id: \.self) { reference in
                            navRow(reference.title, subtitle: "화면에 쓰는 실제 컴포넌트", action: { onOpenDesignReference(reference) }, palette: palette)
                        }
                    }
                    .padding(.top, AgentFlowSpace.u2)
                } label: {
                    Text(UserFacingCopy.diagnosticsSectionTitle)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                }
                .tint(palette.fg3)
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                SectionHeading(text: "정보")
                VStack(alignment: .leading, spacing: 6) {
                    HStack {
                        Text("AgentFlow Mobile")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Text("v\(Self.versionString)")
                            .font(AgentFlowFont.monoSmall)
                            .foregroundStyle(palette.fg4)
                    }
                    Text("계정도 원격 수집도 없습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .padding(15)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("설정")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
        .sheet(isPresented: $editingQuietHours) { quietHoursSheet }
        .confirmationDialog("이 기기를 연결 해제할까요?", isPresented: $confirmingDisconnect, titleVisibility: .visible) {
            Button("연결 해제", role: .destructive) { connection.send(.disconnectThisDevice) }
            Button("취소", role: .cancel) {}
        }
        .task {
            notificationsAuthorized = await NotificationPermission.isAuthorized()
            #if canImport(LocalAuthentication)
            var error: NSError?
            faceIdAvailable = LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
            #endif
        }
    }

    private var quietHours: QuietHours {
        QuietHours(isEnabled: quietEnabled, startMinute: quietStart, endMinute: quietEnd)
    }

    private func timeBinding(_ minutes: Binding<Int>) -> Binding<Date> {
        Binding(
            get: {
                Calendar.current.date(bySettingHour: minutes.wrappedValue / 60, minute: minutes.wrappedValue % 60, second: 0, of: Date()) ?? Date()
            },
            set: { date in
                let parts = Calendar.current.dateComponents([.hour, .minute], from: date)
                minutes.wrappedValue = (parts.hour ?? 0) * 60 + (parts.minute ?? 0)
            }
        )
    }

    private var quietHoursSheet: some View {
        NavigationStack {
            Form {
                Toggle("조용한 시간 사용", isOn: $quietEnabled)
                DatePicker("시작", selection: timeBinding($quietStart), displayedComponents: .hourAndMinute)
                    .disabled(!quietEnabled)
                DatePicker("끝", selection: timeBinding($quietEnd), displayedComponents: .hourAndMinute)
                    .disabled(!quietEnabled)
                Section(footer: Text("이 시간에 생긴 승인 요청은 알림을 울리지 않고 대기함에만 쌓입니다.")) { EmptyView() }
            }
            .contentMargins(.bottom, AgentFlowSpace.u6, for: .scrollContent)
            .navigationTitle("조용한 시간")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("완료") { editingQuietHours = false }
                }
            }
        }
        .presentationDetents([.medium])
        .presentationContentInteraction(.scrolls)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }

    private static var versionString: String {
        (Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String) ?? "dev"
    }

    private func connectionStatus(_ state: ConnectionState) -> String {
        if state.isCheckingHealth { return "확인 중" }
        if state.health?.ok == true { return "연결됨" }
        return "연결 안 됨"
    }

    private func group(_ rows: [AnyView], palette: AgentFlowPalette) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                row.padding(.horizontal, AgentFlowSpace.u3)
                if index < rows.count - 1 {
                    Rectangle().fill(palette.line).frame(height: 1)
                }
            }
        }
        .agentFlowCard()
    }

    private func valueRow(_ title: String, detail: String?, value: String, tone: StatusTone? = nil, palette: AgentFlowPalette) -> some View {
        HStack {
            VStack(alignment: .leading, spacing: 2) {
                Text(title).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                if let detail { Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg3) }
            }
            Spacer(minLength: 0)
            if let tone {
                let tint = palette.color(for: tone)
                let textColor = palette.badgeTextColor(for: tone, isDark: colorScheme == .dark)
                Text(value)
                    .font(AgentFlowFont.xxxs.weight(.semibold))
                    .foregroundStyle(textColor)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 3)
                    .background(Capsule(style: .continuous).fill(tint.opacity(0.13)))
                    .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.26), lineWidth: 1))
            } else {
                Text(value).font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
            }
        }
        .frame(minHeight: 52)
    }

    private func connectorHealthRow(_ connector: ConnectorHealthSummary, palette: AgentFlowPalette) -> some View {
        let tint = palette.color(for: connector.stateTone)
        let textColor = palette.badgeTextColor(for: connector.stateTone, isDark: colorScheme == .dark)
        let subtitleParts = [
            connector.kindDisplayKo,
            connector.transportLabelKo,
            connector.accountLabel,
            connector.boundBotCount > 0 ? "봇 \(connector.boundBotCount)" : nil
        ].compactMap { $0 }
        return HStack(spacing: AgentFlowSpace.u2) {
            VStack(alignment: .leading, spacing: 2) {
                Text(connector.label)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                Text(subtitleParts.joined(separator: " · "))
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                if let error = connector.lastError, !error.isEmpty {
                    Text(error)
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.failed)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 0)
            Text(connector.stateLabelKo)
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(textColor)
                .padding(.horizontal, 8)
                .padding(.vertical, 3)
                .background(Capsule(style: .continuous).fill(tint.opacity(0.15)))
                .overlay(Capsule(style: .continuous).strokeBorder(tint.opacity(0.30), lineWidth: 1))
        }
        .frame(minHeight: 52)
    }

    private func navRow(_ title: String, subtitle: String, action: @escaping () -> Void, palette: AgentFlowPalette) -> some View {
        Button(action: action) {
            NavRowLabel(title: title, subtitle: subtitle)
                .agentFlowCard()
        }
        .buttonStyle(TactileCardButtonStyle())
    }
}

/// 모바일 능력 경계: what opens with Face ID, what needs none, what is never allowed.
public struct CapabilitiesView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("모바일은 데스크톱을 그대로 옮긴 것이 아니라 승인과 검토만 하는 원격 화면입니다.")
                    .font(AgentFlowFont.body).foregroundStyle(palette.fg2)
                section("Face ID가 붙으면 열림", allowed: true, [
                    ("결제 승인", "Face ID"), ("영구 삭제 승인", "Face ID"), ("전체 봇 멈춤 해제", "Face ID"), ("Diff·증거 열람", "Face ID")
                ], palette: palette)
                section("Face ID 없이도 됨", allowed: true, [
                    ("외부 전송 · 범위 밖에 쓰기", "승인"), ("산출물 검수 서명", "승인"), ("작업 조회 · 머지/승인 실행", "허용")
                ], palette: palette)
                section("영구 금지", allowed: false, [
                    ("인계 받기", "데스크톱 전용"), ("비밀 키 원문 보기", "차단"), ("원시 백업 내보내기", "차단"),
                    ("확인 기준 · 안전 규칙 편집", "금지"), ("음성 승인", "금지")
                ], palette: palette)
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("모바일 능력 경계")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.large)
        #endif
    }

    private func section(_ title: String, allowed: Bool, _ rows: [(String, String)], palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: title)
            VStack(spacing: 0) {
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    HStack(spacing: AgentFlowSpace.u3) {
                        Image(systemName: allowed ? "checkmark" : "xmark")
                            .font(.system(size: 12, weight: .bold))
                            .foregroundStyle(allowed ? palette.done : palette.failed)
                            .accessibilityHidden(true)
                        Text(row.0).font(AgentFlowFont.ui).foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        KindTag(row.1)
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: 48)
                    if index < rows.count - 1 { Divider().overlay(palette.line2) }
                }
            }
            .agentFlowCard()
        }
    }
}

/// 결과 코드: button states and the `af` exit-code legend.
public struct ResultCodesView: View {
    @Environment(\.colorScheme) private var colorScheme

    public init() {}

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                InlineNotice(
                    tone: .needs,
                    icon: "network",
                    title: "낙관적 표시 금지",
                    detail: "모바일은 네트워크 왕복이 끼므로 이 상태가 데스크톱보다 자주 보입니다. 서버가 답하기 전에는 완료로 표시하지 않습니다."
                )
                SectionHeading(text: "버튼 상태")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    ResultButton(title: "승인", phase: .idle) {}
                    ResultButton(title: "승인", phase: .accepted) {}
                    ResultButton(title: "승인", phase: .awaitingSnapshot) {}
                    ResultButton(title: "승인", phase: .refused(code: "busy · 나중에 다시")) {}
                }
                .allowsHitTesting(false)
                SectionHeading(text: "종료 코드")
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    ForEach(AfExitCode.allCases, id: \.self) { code in
                        ExitCodeBadge(exitCode: code)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
            }
            .padding(.horizontal, AgentFlowSpace.u4)
            .padding(.top, AgentFlowSpace.u4)
            .padding(.bottom, AgentFlowLayout.scrollBottomClearance)
        }
        .screenBackground(palette)
        .navigationTitle("결과 코드")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
    }
}
