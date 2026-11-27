import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 기기 연결: QR 읽기 → 호스트 확인 → 권한 범위 → Face ID·알림 → 연결 완료. The server decides
/// whether the ticket is accepted; the phone only reports what happened.
public struct PairingFlowView: View {
    private enum EntryMode: String, CaseIterable {
        case uri
        case manual

        var title: String {
            switch self {
            case .uri: return "QR · 연결 주소"
            case .manual: return "직접 입력"
            }
        }
    }

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private let connection: ConnectionStore
    private let hardwareSecureEnclaveAvailable: Bool
    private let onRegisterBiometrics: () -> Void
    private let onRequestNotifications: () -> Void
    private let onClose: () -> Void
    @State private var entryMode: EntryMode = .uri
    @State private var pasted = ""
    @State private var manualHost = ""
    @State private var manualCredential = ""
    @State private var manualScope: MobileScope = .standard
    @State private var manualError: String?
    @State private var showingRelaunchGuide = false

    public init(
        connection: ConnectionStore,
        hardwareSecureEnclaveAvailable: Bool = true,
        onRegisterBiometrics: @escaping () -> Void,
        onRequestNotifications: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.connection = connection
        self.hardwareSecureEnclaveAvailable = hardwareSecureEnclaveAvailable
        self.onRegisterBiometrics = onRegisterBiometrics
        self.onRequestNotifications = onRequestNotifications
        self.onClose = onClose
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    switch connection.state.stage {
                    case .idle, .scanned:
                        scanStep(palette: palette)
                    case .hostCheck:
                        hostStep(palette: palette)
                    case .qrSummary:
                        qrSummaryStep(palette: palette)
                    case .scope:
                        scopeStep(palette: palette)
                    case .permissions:
                        permissionsStep(palette: palette)
                    case .connecting:
                        ProgressView("연결 중").frame(maxWidth: .infinity).padding(.top, 40)
                    case .connected:
                        connectedStep(palette: palette)
                    case .failed(let reason):
                        failedStep(reason, palette: palette)
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
                .animation(reduceMotion ? nil : AgentFlowMotion.spring, value: connection.state.stage)
            }
            .screenBackground(palette)
            .navigationTitle("기기 연결")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") {
                        connection.send(.cancelPendingPairing)
                        onClose()
                    }
                }
            }
        }
    }

    /// Large mockup title with the "N / 4" counter (and an optional note) under it.
    private func stepHeader(_ title: String, counter: String, note: String? = nil, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(AgentFlowFont.display).foregroundStyle(palette.fg)
            Text(note.map { "\(counter) · \($0)" } ?? counter)
                .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
        }
    }

    @discardableResult
    private func startPairing(_ uri: String) -> Bool {
        manualError = nil
        connection.send(.submitPairingURI(uri))
        connection.send(.confirmPendingPairing)
        return connection.state.stage != .idle
    }

    private func startManualPairing() {
        do {
            let uri = try PairingUriParser.buildManualPairingURI(
                host: manualHost,
                credential: manualCredential,
                scope: manualScope
            )
            startPairing(uri)
        } catch {
            manualError = error.localizedDescription
        }
    }

    private func scanStep(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            Text("기기 연결").font(AgentFlowFont.display).foregroundStyle(palette.fg)
            HStack(spacing: AgentFlowSpace.u2) {
                ForEach(EntryMode.allCases, id: \.self) { mode in
                    FilterChip(title: mode.title, isSelected: entryMode == mode) {
                        entryMode = mode
                        manualError = nil
                    }
                }
            }

            if entryMode == .uri {
                if QrScannerView.isAvailable {
                    QrScannerView { code in startPairing(code) }
                        .frame(height: 240)
                        .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                }
                Text("데스크톱의 기기 연결 화면에 뜬 QR을 읽거나, 연결 주소를 붙여 넣으세요.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                TextField("agentflow://pair?…", text: $pasted, axis: .vertical)
                    .urlInputTraits()
                    .font(AgentFlowFont.monoSmall)
                    .padding(AgentFlowSpace.u3)
                    .frame(minHeight: 44)
                    .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                    .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                if let error = connection.state.errorMessage {
                    RefusalNoticeBanner(title: "주소를 읽지 못했습니다", detail: error)
                }
                InlineNotice(
                    tone: .failed,
                    icon: "exclamationmark.shield",
                    title: "본인 소유의 Tailnet 호스트인지 확인하세요",
                    detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 넘어갑니다."
                )
                Button("호스트 확인하고 연결") { startPairing(pasted) }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(pasted.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            } else {
                Text("데스크톱 호스트 주소와 연결 코드 또는 세션 토큰을 직접 입력하세요.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("호스트 주소")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    TextField("https://desk.tail.ts.net 또는 http://127.0.0.1:4317", text: $manualHost)
                        .urlInputTraits()
                        .font(AgentFlowFont.monoSmall)
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                    Text("연결 코드 또는 세션 토큰")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    SecureField("연결 코드(afp_…) 또는 토큰(cds_…)", text: $manualCredential)
                        .urlInputTraits()
                        .font(AgentFlowFont.monoSmall)
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: 1))
                    Text("권한")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    HStack(spacing: AgentFlowSpace.u2) {
                        ForEach(MobileScope.allCases, id: \.self) { scope in
                            FilterChip(title: scope.localizedLabelKo, isSelected: manualScope == scope) {
                                manualScope = scope
                            }
                        }
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                if let error = manualError ?? connection.state.errorMessage {
                    RefusalNoticeBanner(title: "연결 정보를 확인해 주세요", detail: error)
                }
                InlineNotice(
                    tone: .failed,
                    icon: "exclamationmark.shield",
                    title: "본인 소유의 Tailnet 호스트인지 확인하세요",
                    detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 넘어갑니다."
                )
                Button("호스트 확인하고 연결") { startManualPairing() }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(
                        manualHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            || manualCredential.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    )
            }
            Text("기기 키는 기기 보안 저장소에 보관되고 서버로 나가지 않습니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
    }

    // 1 / 4
    @ViewBuilder
    private func hostStep(palette: AgentFlowPalette) -> some View {
        if let pending = connection.state.pendingConfirmation {
            let payload = pending.payload
            let host = pending.targetHost
            stepHeader("호스트 확인", counter: "1 / 4", palette: palette)
            KeyValueCard(rows: [
                ("호스트", host),
                ("네트워크", (PairingVerification.tailnetName(host: host).map { "\($0) · Tailnet" }) ?? pending.transport.displayLabel),
                ("환경", payload.environmentId ?? "—"),
                ("엔진 버전", Self.afVersionLabel(connection.state.hostEnvironment)),
                ("권한", payload.scope.localizedLabelKo)
            ])
            InlineNotice(
                tone: .failed,
                icon: "exclamationmark.shield",
                title: "본인 소유의 Tailnet인지 확인하세요",
                detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 그쪽으로 넘어갑니다. Tailnet 이름과 기기 이름을 데스크톱 화면과 직접 대조해 주세요."
            )
            if let code = PairingVerification.comparison(for: payload) {
                VStack(spacing: 6) {
                    Text("데스크톱에 표시된 코드").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    Text(code)
                        .font(.system(size: 30, weight: .bold, design: .monospaced))
                        .tracking(3.5)
                        .foregroundStyle(palette.fg)
                    Text("두 화면의 코드가 같아야 합니다")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity)
                .padding(AgentFlowSpace.u4)
                .agentFlowCard()
            }
            Button(PairingVerification.comparison(for: payload) == nil ? "호스트를 확인했습니다" : "코드가 같습니다") { connection.send(.hostCodeMatches) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
            Button { connection.send(.hostCodeMismatch) } label: {
                Text("다릅니다 · 중단").frame(maxWidth: .infinity)
            }
            .buttonStyle(DangerButtonStyle())
        }
    }

    private static func afVersionLabel(_ state: HostEnvironmentState) -> String {
        switch state {
        case .idle: return "—"
        case .loading: return "확인 중"
        case .loaded(let environment): return environment.afVersion ?? "호스트가 알려 주지 않음"
        case .failed: return "확인하지 못함"
        }
    }

    @ViewBuilder
    private func qrSummaryStep(palette: AgentFlowPalette) -> some View {
        if let pending = connection.state.pendingConfirmation {
            stepHeader("QR 읽기", counter: "2 / 4", palette: palette)
            KindTag(pending.redactedSummaryURI)
            KeyValueCard(rows: [
                ("호스트", pending.targetHost),
                ("환경", pending.payload.environmentId ?? "—"),
                ("권한", pending.payload.scope.localizedLabelKo)
            ])
            Button("다음") { connection.send(.qrSummaryConfirmed) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
        }
    }

    @ViewBuilder
    private func scopeStep(palette: AgentFlowPalette) -> some View {
        let granted = connection.state.pendingConfirmation?.payload.scope ?? .readonly
        stepHeader("이 기기의 권한", counter: "3 / 4", note: "나중에 데스크톱에서만 바꿀 수 있습니다", palette: palette)
        Text("범위는 데스크톱이 QR에 담아 준 값으로 정해집니다. 바꾸려면 데스크톱에서 다시 시작하세요.")
            .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        scopeCard(title: "승인·검토", label: "승인 가능", detail: "확인 목록을 보고 승인·거절할 수 있습니다. 고위험 건은 Face ID가 따로 붙습니다.", selected: granted == .standard, palette: palette)
        scopeCard(title: "보기만", label: "읽기 전용", detail: "상태와 Diff를 볼 수 있고 아무것도 바꾸지 못합니다.", selected: granted == .readonly, palette: palette)
        SectionHeading(text: "어느 쪽을 골라도 막히는 것")
        VStack(spacing: 0) {
            let blockedRows: [(String, String)] = [
                ("인계 받기", "데스크톱 로컬 전용"),
                ("비밀 키 원문 보기", "차단"),
                ("원시 백업 내보내기", "차단"),
                ("확인 기준·안전 규칙 편집", "금지")
            ]
            ForEach(Array(blockedRows.enumerated()), id: \.offset) { index, row in
                HStack(spacing: AgentFlowSpace.u3) {
                    Image(systemName: "xmark")
                        .font(.system(size: 12, weight: .bold))
                        .foregroundStyle(palette.failed)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.0)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(row.1)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg4)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 15)
                .padding(.vertical, 11)
                if index < blockedRows.count - 1 {
                    Rectangle().fill(palette.line).frame(height: 1)
                }
            }
        }
        .agentFlowCard()
        Button("이 권한으로 연결") { connection.send(.scopeAccepted) }
            .buttonStyle(AchromaticPrimaryButtonStyle())
    }

    private func scopeCard(title: String, label: String, detail: String, selected: Bool, palette: AgentFlowPalette) -> some View {
        HStack(alignment: .top, spacing: AgentFlowSpace.u3) {
            Image(systemName: selected ? "checkmark.circle.fill" : "circle")
                .foregroundStyle(selected ? palette.done : palette.fg4)
            VStack(alignment: .leading, spacing: 4) {
                HStack {
                    Text(title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                    KindTag(label)
                }
                Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
            }
            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .opacity(selected ? 1 : 0.5)
    }

    @ViewBuilder
    private func permissionsStep(palette: AgentFlowPalette) -> some View {
        let state = connection.state
        let canFinish = PairingVerification.canCompletePairing(
            biometricRegistered: state.biometricRegistered,
            hardwareSecureEnclaveAvailable: hardwareSecureEnclaveAvailable
        )
        stepHeader("권한 등록", counter: "4 / 4", palette: palette)
        if hardwareSecureEnclaveAvailable {
            permissionCard(
                title: "Face ID",
                badge: "필수",
                detail: "결제와 영구 삭제 승인, 전체 봇 멈춤 해제에 쓰입니다.",
                done: state.biometricRegistered,
                actionTitle: "Face ID 등록",
                action: onRegisterBiometrics,
                palette: palette
            )
        } else {
            InlineNotice(
                tone: .needs,
                icon: "desktopcomputer",
                title: "시뮬레이터 · 보안 칩 없음",
                detail: "이 환경에서는 보안 칩과 Face ID를 사용할 수 없습니다. 생체 인증 없이 연결을 완료할 수 있으며, 고위험 승인은 실제 기기나 데스크톱에서 확인해야 합니다."
            )
        }
        if let error = state.errorMessage {
            RefusalNoticeBanner(title: "권한 등록을 완료하지 못했습니다", detail: error)
        }
        permissionCard(
            title: "알림",
            badge: "권장",
            detail: "\"봇이름: 종류 승인 필요\" 형식으로만 보냅니다. 허용하면 이 기기의 푸시 주소를 연결한 Desk에 등록합니다.",
            done: state.notificationsAllowed != nil,
            actionTitle: "알림 허용",
            action: onRequestNotifications,
            palette: palette
        )
        KeyValueCard(rows: [
            ("기기 키", hardwareSecureEnclaveAvailable ? "기기 보안 저장소에 보관 · 서버로 나가지 않음" : "보안 칩 없음 · 생체 인증 없이 연결"),
            ("티켓", "1회용 · 짧은 시간 뒤 만료")
        ])
        Button(hardwareSecureEnclaveAvailable || state.biometricRegistered ? "완료" : "생체 인증 없이 완료") {
            connection.send(.finishPairing)
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
        .disabled(!canFinish)
    }

    private func permissionCard(title: String, badge: String, detail: String, done: Bool, actionTitle: String, action: @escaping () -> Void, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack {
                Text(title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                KindTag(badge)
                Spacer(minLength: 0)
                if done { Image(systemName: "checkmark.circle.fill").foregroundStyle(palette.done) }
            }
            Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
            if !done {
                Button(actionTitle, action: action).buttonStyle(SurfaceSecondaryButtonStyle())
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    // 연결 완료
    @ViewBuilder
    private func connectedStep(palette: AgentFlowPalette) -> some View {
        let state = connection.state
        let host = state.activeProfile?.label ?? "호스트"
        Text("연결됨").font(AgentFlowFont.display).foregroundStyle(palette.fg)
        InlineNotice(
            tone: .done,
            icon: "checkmark.circle",
            title: "\(host)에 연결됐습니다",
            detail: "권한 \(state.activeProfile?.scope.localizedLabelKo ?? "—") · Face ID \(state.biometricRegistered ? "등록됨" : "미등록")"
        )
        DeviceListSection(connection: connection)
        Button("확인으로") {
            connection.send(.dismissPairingResult)
            onClose()
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
    }

    // 연결 실패
    @ViewBuilder
    private func failedStep(_ reason: PairingFailureReason, palette: AgentFlowPalette) -> some View {
        Text("연결하지 못했습니다").font(AgentFlowFont.display).foregroundStyle(palette.fg)
        failureCard("티켓이 만료됐습니다", "QR의 티켓은 짧은 시간만 유효합니다. 데스크톱에서 코드를 다시 띄워 주세요.", active: reason == .ticketExpired, palette: palette)
        failureCard("Tailnet에 들어와 있지 않습니다", "휴대폰이 같은 Tailnet에 연결돼 있어야 합니다. VPN을 켠 뒤 다시 시도해 주세요.", active: reason == .notOnTailnet, palette: palette)
        failureCard("코드가 다릅니다", "연결을 중단했습니다. 다른 기기가 같은 QR을 읽었을 수 있으니 데스크톱에서 새로 시작하세요.", active: reason == .codeMismatch, palette: palette)
        if case .other(let message) = reason {
            RefusalNoticeBanner(title: "서버 응답", detail: message)
        }
        Button("다시 시도") { connection.send(.dismissPairingResult) }
            .buttonStyle(AchromaticPrimaryButtonStyle())
        Button("데스크톱에서 코드 다시 띄우기 안내") { showingRelaunchGuide = true }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .sheet(isPresented: $showingRelaunchGuide) { relaunchGuide(palette: palette) }
    }

    private func relaunchGuide(palette: AgentFlowPalette) -> some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    ForEach(Array([
                        "데스크톱의 AgentFlow에서 설정의 기기 연결 화면을 엽니다.",
                        "기존 QR이 만료됐다면 코드를 새로 띄웁니다. 티켓은 짧은 시간만 유효합니다.",
                        "이 기기에서 새 QR을 읽거나 연결 주소를 붙여 넣고, 데스크톱에 뜬 코드와 화면의 코드를 대조합니다."
                    ].enumerated()), id: \.offset) { index, text in
                        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                            Text("\(index + 1)").font(AgentFlowFont.mono.weight(.bold)).foregroundStyle(palette.fg3)
                            Text(text).font(AgentFlowFont.body).foregroundStyle(palette.fg)
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
            .screenBackground(palette)
            .navigationTitle("코드 다시 띄우기")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("닫기") { showingRelaunchGuide = false } } }
        }
        .presentationDetents([.medium])
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }

    private func failureCard(_ title: String, _ detail: String, active: Bool, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
            Text(detail).font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
        }
        .padding(13)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard(
            cornerRadius: AgentFlowRadius.xl,
            elevation: .lift1,
            borderColor: active ? palette.failed.opacity(0.65) : nil,
            tintColor: active ? palette.failed.opacity(0.08) : nil
        )
        .opacity(active ? 1 : 0.6)
    }
}

/// Devices the connected Desk knows about, with revoke.
struct DeviceListSection: View {
    private func pushLine(_ state: ConnectionState) -> String? {
        guard let push = state.serverPush else { return nil }
        if !push.apns { return "이 Desk는 푸시를 보내도록 설정되어 있지 않아 알림은 앱을 열었을 때만 옵니다." }
        switch state.pushRegistration {
        case .registered: return "푸시 주소를 Desk에 등록했습니다."
        case .failed(let message): return "푸시 주소를 등록하지 못했습니다: \(message)"
        case .notRegistered: return "이 기기의 푸시 주소는 아직 Desk에 등록되지 않았습니다."
        }
    }

    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let state = connection.state
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "이 데스크톱에 연결된 기기")
            if let error = state.devicesError {
                RefusalNoticeBanner(title: "기기 목록을 불러오지 못했습니다", detail: error)
            } else if state.devices.isEmpty {
                EmptyStateCard(title: "기기 목록이 비어 있습니다", detail: "서버가 알려 준 기기가 없습니다.")
            }
            ForEach(state.devices) { device in
                HStack {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(device.isCurrent ? "이 기기 · \(device.label)" : device.label)
                            .font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                        if let scope = device.scopeLabel {
                            Text(scope)
                                .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                        }
                        if let lastSeenAt = device.lastSeenAt {
                            Text("마지막 접속 \(RelativeAge.label(from: lastSeenAt, now: Date()))")
                                .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                        }
                    }
                    Spacer(minLength: 0)
                    if device.isCurrent {
                        KindTag("현재")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
            }
            if let push = pushLine(state) {
                Text(push)
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            Text("이 기기는 설정에서 연결을 해제할 수 있습니다. 다른 기기는 데스크톱에서만 해제할 수 있습니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
        .onAppear { connection.send(.loadDevices) }
    }
}
