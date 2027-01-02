import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

/// 기기 연결: QR 읽기 → 호스트 확인 → 권한 범위 → Face ID·알림 → 연결 완료. The server decides
/// whether the ticket is accepted; the phone only reports what happened.
public struct PairingFlowView: View {
    private enum EntryMode: String, CaseIterable {
        case guide
        case uri
        case manual
    }

    @Environment(\.scenePhase) private var scenePhase
    @Environment(\.openURL) private var openURL
    @State private var cameraAccess = PairingCameraAccess.unavailable
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.naraSheetCoordinator) private var sheetCoordinator
    private let connection: ConnectionStore
    private let hardwareSecureEnclaveAvailable: Bool
    private let showsLaterAction: Bool
    private let onSkipForNow: (() -> Void)?
    private let onRegisterBiometrics: () -> Void
    private let onRequestNotifications: () -> Void
    private let onClose: () -> Void
    @State private var entryMode: EntryMode = .guide
    @State private var pasted = ""
    @State private var manualHost = ""
    @State private var manualCredential = ""
    @State private var showingRelaunchGuide = false
    @State private var isRequestingCamera = false
    @State private var lastConsumedDeepLinkRevision = 0

    public init(
        connection: ConnectionStore,
        hardwareSecureEnclaveAvailable: Bool = true,
        showsLaterAction: Bool = false,
        onSkipForNow: (() -> Void)? = nil,
        onRegisterBiometrics: @escaping () -> Void,
        onRequestNotifications: @escaping () -> Void,
        onClose: @escaping () -> Void
    ) {
        self.connection = connection
        self.hardwareSecureEnclaveAvailable = hardwareSecureEnclaveAvailable
        self.showsLaterAction = showsLaterAction
        self.onSkipForNow = onSkipForNow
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
                        ProgressView("연결 중").frame(maxWidth: .infinity).padding(.top, AgentFlowLegacySpace.v40)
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
                    Button {
                        connection.send(.cancelPendingPairing)
                        onClose()
                    } label: {
                        Text("닫기")
                            .frame(minWidth: 44, minHeight: 44)
                            .contentShape(Rectangle())
                    }
                }
            }
        }
        .overlay {
            if showingRelaunchGuide {
                relaunchGuide(palette: palette)
            }
        }
        .onDisappear {
            if showingRelaunchGuide {
                sheetCoordinator?.popOverlay(id: "pairing-relaunch-guide")
            }
        }
    }

    /// Large mockup title with the "N / 4" counter (and an optional note) under it.
    private func stepHeader(_ title: String, counter: String, note: String? = nil, palette: AgentFlowPalette) -> some View {
        let activeStep: Int = {
            switch connection.state.stage {
            case .hostCheck: return 0
            case .qrSummary: return 1
            case .scope: return 2
            case .permissions, .connecting: return 3
            case .connected: return 4
            default: return -1
            }
        }()
        let labels = ["호스트", "QR", "권한", "등록"]
        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if activeStep >= 0 {
                NaraFlow(
                    steps: labels.enumerated().map { idx, label in
                        let stepState: NaraFlowStepState
                        if idx < activeStep { stepState = .done }
                        else if idx == activeStep { stepState = .active }
                        else { stepState = .pending }
                        return NaraFlowStep(id: label, title: label, owner: "\(idx + 1)", state: stepState)
                    }
                )
            }
            Text(title).font(AgentFlowFont.display).foregroundStyle(palette.fg)
            Text(note.map { "\(counter) · \($0)" } ?? counter)
                .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
        }
    }

    @discardableResult
    private func startPairing(_ uri: String) -> Bool {
        connection.send(.submitPairingURI(uri))
        connection.send(.confirmPendingPairing)
        return connection.state.stage != .idle
    }

    private func startManualPairing() {
        connection.send(.startManualPairing(host: manualHost, credential: manualCredential))
    }

    private var pastedBinding: Binding<String> {
        Binding(
            get: { pasted },
            set: { next in
                pasted = next
                if connection.state.errorMessage != nil {
                    connection.send(.clearPairingError)
                }
            }
        )
    }

    private var manualHostBinding: Binding<String> {
        Binding(
            get: { manualHost },
            set: { next in
                manualHost = next
                if connection.state.errorMessage != nil {
                    connection.send(.clearPairingError)
                }
            }
        )
    }

    private var manualCredentialBinding: Binding<String> {
        Binding(
            get: { manualCredential },
            set: { next in
                manualCredential = next
                if connection.state.errorMessage != nil {
                    connection.send(.clearPairingError)
                }
            }
        )
    }

    private func syncIncomingDeepLinkIfNeeded() {
        let revision = connection.state.deepLinkRevision
        guard revision != lastConsumedDeepLinkRevision else { return }
        lastConsumedDeepLinkRevision = revision
        let incoming = connection.state.pairingInput
        guard !incoming.isEmpty, connection.state.errorMessage != nil else { return }
        pasted = incoming
        if connection.state.stage == .idle, entryMode != .uri {
            entryMode = .uri
        }
    }

    private func openAppSettings() {
        #if os(iOS)
        if let url = URL(string: UIApplication.openSettingsURLString) {
            openURL(url)
        }
        #endif
    }

    @ViewBuilder
    private func pastedLinkControls(palette: AgentFlowPalette) -> some View {
        TextField("agentflow://pair?…", text: pastedBinding, axis: .vertical)
            .urlInputTraits()
            .font(AgentFlowFont.monoSmall)
            .padding(AgentFlowSpace.u3)
            .frame(minHeight: 44)
            .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
            .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
        InlineNotice(
            tone: .failed,
            icon: "exclamationmark.shield",
            title: "본인 소유의 Tailnet 호스트인지 확인하세요",
            detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 넘어갑니다."
        )
        Button("호스트 확인하고 연결") { startPairing(pasted) }
            .buttonStyle(AchromaticPrimaryButtonStyle())
            .disabled(pasted.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
    }

    private func triggerLaterOrClose() {
        if showsLaterAction, let onSkipForNow {
            onSkipForNow()
        } else {
            connection.send(.cancelPendingPairing)
            onClose()
        }
    }

    private func openQrScanner() {
        connection.send(.clearPairingError)
        let current = PairingCameraAccess.statusOnly()
        cameraAccess = current
        entryMode = .uri
        guard current == .notDetermined, !isRequestingCamera else { return }
        isRequestingCamera = true
        Task {
            let updated = await PairingCameraAccess.requestIfNeeded()
            await MainActor.run {
                cameraAccess = updated
                isRequestingCamera = false
            }
        }
    }

    private func macSetupGuide(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            Text("Mac에서 QR 코드를 여세요")
                .font(AgentFlowFont.display)
                .foregroundStyle(palette.fg)
            ForEach(Array([
                "Nara에서 설정을 여세요.",
                "휴대폰과 기기를 선택하세요.",
                "휴대폰 연결을 누르세요."
            ].enumerated()), id: \.offset) { index, text in
                HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                    Text("\(index + 1)")
                        .font(AgentFlowFont.monoSmall.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    Text(text)
                        .font(AgentFlowFont.body)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func scanStep(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            switch entryMode {
            case .guide:
                if let error = connection.state.errorMessage {
                    RefusalNoticeBanner(title: "연결 정보를 확인해 주세요", detail: error)
                }
                macSetupGuide(palette: palette)
                Button("QR 코드 스캔") {
                    openQrScanner()
                }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                Button("주소와 코드로 연결") {
                    connection.send(.clearPairingError)
                    entryMode = .manual
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                Button(showsLaterAction ? "나중에 연결" : "취소") {
                    triggerLaterOrClose()
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            case .uri:
                if let error = connection.state.errorMessage {
                    RefusalNoticeBanner(title: "연결 정보를 확인해 주세요", detail: error)
                    Button("주소 수정") {
                        connection.send(.clearPairingError)
                        entryMode = .manual
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("pairing-edit-address-button")
                }
                if cameraAccess == .denied {
                    InlineNotice(
                        tone: .failed,
                        icon: "camera",
                        title: "카메라 권한이 필요해요",
                        detail: showsLaterAction
                            ? "권한을 거절했어요. 주소와 코드로 연결하거나 나중에 연결할 수 있어요."
                            : "권한을 거절했어요. 주소와 코드로 연결할 수 있어요."
                    )
                    Button("주소와 코드로 연결") {
                        connection.send(.clearPairingError)
                        entryMode = .manual
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    Button("설정 열기") {
                        openAppSettings()
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    Text("데스크톱의 기기 연결 화면에 뜬 연결 주소를 붙여 넣으세요.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                    pastedLinkControls(palette: palette)
                    if showsLaterAction {
                        Button("나중에 연결") {
                            triggerLaterOrClose()
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                } else {
                    if cameraAccess == .ready && scenePhase == .active {
                        QrScannerView { code in startPairing(code) }
                            .frame(height: 240)
                            .clipShape(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous))
                            .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                    } else if cameraAccess == .notDetermined {
                        Button("카메라 허용") {
                            openQrScanner()
                        }
                        .buttonStyle(SurfaceSecondaryButtonStyle())
                    }
                    Text(cameraAccess == .ready ? "데스크톱의 기기 연결 화면에 뜬 QR을 읽거나, 연결 주소를 붙여 넣으세요." : "데스크톱의 기기 연결 화면에 뜬 연결 주소를 붙여 넣으세요.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                    pastedLinkControls(palette: palette)
                    Button("주소와 코드로 연결") {
                        connection.send(.clearPairingError)
                        entryMode = .manual
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    Button("취소") {
                        connection.send(.clearPairingError)
                        entryMode = .guide
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                }
            case .manual:
                if let error = connection.state.errorMessage {
                    RefusalNoticeBanner(title: "연결 정보를 확인해 주세요", detail: error)
                    Button("주소 수정") {
                        connection.send(.clearPairingError)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .accessibilityIdentifier("pairing-manual-edit-address-button")
                }
                Text("데스크톱 호스트 주소와 연결 코드 또는 세션 토큰을 직접 입력하세요.")
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg2)
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("호스트 주소")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    TextField("https://desk.tail.ts.net 또는 http://127.0.0.1:4317", text: manualHostBinding)
                        .urlInputTraits()
                        .font(AgentFlowFont.monoSmall)
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                    Text("연결 코드 또는 세션 토큰")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg3)
                    SecureField("연결 코드(afp_…) 또는 토큰(cds_…)", text: manualCredentialBinding)
                        .urlInputTraits()
                        .font(AgentFlowFont.monoSmall)
                        .padding(AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).fill(palette.s2))
                        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous).strokeBorder(palette.line2, lineWidth: AgentFlowBorder.hairline))
                    Text("권한은 데스크톱이 연결 코드를 만들 때 정해지고, 연결 뒤 이 화면에 표시됩니다.")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()

                InlineNotice(
                    tone: .failed,
                    icon: "exclamationmark.shield",
                    title: "본인 소유의 Tailnet 호스트인지 확인하세요",
                    detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 넘어갑니다."
                )
                Button(connection.state.errorMessage == nil ? "호스트 확인하고 연결" : "다시 시도") { startManualPairing() }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(
                        manualHost.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            || manualCredential.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    )
                Button("취소") {
                    connection.send(.clearPairingError)
                    entryMode = .guide
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
            }
            Text("기기 키는 기기 보안 저장소에 보관되고 서버로 나가지 않습니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
        .onAppear {
            cameraAccess = scenePhase == .active ? PairingCameraAccess.statusOnly() : .unavailable
            syncIncomingDeepLinkIfNeeded()
        }
        .onChange(of: scenePhase) { _, phase in
            cameraAccess = phase == .active ? PairingCameraAccess.statusOnly() : .unavailable
        }
        .onChange(of: connection.state.deepLinkRevision) { _, _ in
            syncIncomingDeepLinkIfNeeded()
        }
        .onDisappear { cameraAccess = .unavailable }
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
                ("환경", Self.environmentLabel(connection.state.hostEnvironment, payload: payload)),
                ("엔진 버전", Self.afVersionLabel(connection.state.hostEnvironment)),
                ("권한", payload.scope.permissionSummaryKo)
            ])
            expiryLine(payload, palette: palette)
            InlineNotice(
                tone: .failed,
                icon: "exclamationmark.shield",
                title: "본인 소유의 Tailnet인지 확인하세요",
                detail: "이름이 비슷한 다른 호스트에 붙으면 승인 권한이 그쪽으로 넘어갑니다. Tailnet 이름과 기기 이름을 데스크톱 화면과 직접 대조해 주세요."
            )
            if let code = PairingVerification.comparison(for: payload) {
                VStack(spacing: AgentFlowSpace.u1_5) {
                    Text("데스크톱에 표시된 코드").font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                    Text(code)
                        .font(.system(size: AgentFlowLegacyTypeSize.v30, weight: .bold, design: .monospaced))
                        .tracking(3.5)
                        .foregroundStyle(palette.fg)
                    Text("두 화면의 코드가 같아야 합니다")
                        .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
                }
                .frame(maxWidth: .infinity)
                .padding(AgentFlowSpace.u4)
                .agentFlowCard()
            }
            let waitingForEnvCheck = !(payload.environmentId?.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ?? true)
                && connection.state.hostEnvironment == .loading
            Button(PairingVerification.comparison(for: payload) == nil ? "호스트를 확인했습니다" : "코드가 같습니다") { connection.send(.hostCodeMatches) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
                .disabled(waitingForEnvCheck)
            Button { connection.send(.hostCodeMismatch) } label: {
                Text("다릅니다 · 중단").frame(maxWidth: .infinity)
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
        }
    }

    private static func environmentLabel(_ state: HostEnvironmentState, payload: PairingPayload) -> String {
        if case .loaded(let environment) = state, let id = environment.environmentId, !id.isEmpty {
            return id
        }
        return payload.environmentId ?? "—"
    }

    private func expiryLine(_ payload: PairingPayload, palette: AgentFlowPalette) -> some View {
        TimelineView(.periodic(from: .now, by: 1)) { context in
            Label(payload.expiryLabelKo(now: context.date), systemImage: "hourglass")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(payload.isExpired(at: context.date) ? palette.failed : palette.fg3)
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
                ("환경", Self.environmentLabel(connection.state.hostEnvironment, payload: pending.payload)),
                ("권한", pending.payload.scope.permissionSummaryKo)
            ])
            Button("다음") { connection.send(.qrSummaryConfirmed) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
        }
    }

    @ViewBuilder
    private func scopeStep(palette: AgentFlowPalette) -> some View {
        let requested = connection.state.pendingConfirmation?.payload.scope ?? .standard
        stepHeader("이 기기의 권한", counter: "3 / 4", note: "나중에 데스크톱에서만 바꿀 수 있습니다", palette: palette)
        HStack(spacing: AgentFlowSpace.u2) {
            Image(systemName: "checkmark.shield")
                .foregroundStyle(palette.done)
                .accessibilityHidden(true)
            Text(requested.permissionSummaryKo)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
            Spacer(minLength: 0)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityElement(children: .combine)
        Text("권한은 데스크톱 QR이 정합니다. 연결이 끝나면 데스크톱이 실제로 허용한 권한을 보여 드립니다.")
            .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        SectionHeading(text: "휴대폰에서는 막히는 것")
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
                        .font(.system(size: AgentFlowTypeSize.xxxs, weight: .bold))
                        .foregroundStyle(palette.failed)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text(row.0)
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(row.1)
                            .font(AgentFlowFont.xxxs)
                            .foregroundStyle(palette.fg4)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, AgentFlowLegacySpace.v15)
                .padding(.vertical, AgentFlowLegacySpace.v11)
                if index < blockedRows.count - 1 {
                    Rectangle().fill(palette.line).frame(height: 1)
                }
            }
        }
        .agentFlowCard()
        Button("이 권한으로 연결") { connection.send(.scopeAccepted) }
            .buttonStyle(AchromaticPrimaryButtonStyle())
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
        if let error = state.biometricRegistrationError {
            RefusalNoticeBanner(title: "권한 등록을 완료하지 못했습니다", detail: error)
        }
        permissionCard(
            title: "알림",
            badge: "권장",
            detail: "\"봇이름: 종류 승인 필요\" 형식으로만 보냅니다. 허용하면 이 기기의 푸시 주소를 연결한 Nara에 등록합니다.",
            done: state.notificationsAllowed != nil,
            actionTitle: "알림 허용",
            action: onRequestNotifications,
            palette: palette
        )
        KeyValueCard(rows: [
            ("기기 키", hardwareSecureEnclaveAvailable ? "기기 보안 저장소에 보관 · 서버로 나가지 않음" : "보안 칩 없음 · 생체 인증 없이 연결")
        ])
        if let payload = state.pendingConfirmation?.payload {
            expiryLine(payload, palette: palette)
        }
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
            detail: "권한 \(state.activeProfile?.scope.permissionSummaryKo ?? "—") · Face ID \(state.biometricRegistered ? "등록됨" : "미등록")"
        )
        DeviceListSection(connection: connection)
        Button("확인으로") {
            connection.send(.dismissPairingResult)
            onClose()
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
    }

    @ViewBuilder
    private func failedStep(_ reason: PairingFailureReason, palette: AgentFlowPalette) -> some View {
        Text("연결하지 못했습니다").font(AgentFlowFont.display).foregroundStyle(palette.fg)
        failureCard(reason)
        if connection.state.pairingRetry != nil {
            Button("다시 연결") { connection.send(.retryPairing(now: Date())) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
            Button("새 QR 읽기") { connection.send(.dismissPairingResult) }
                .buttonStyle(SurfaceSecondaryButtonStyle())
        } else {
            Button("새 QR 읽기") { connection.send(.dismissPairingResult) }
                .buttonStyle(AchromaticPrimaryButtonStyle())
            Button("데스크톱에서 코드 다시 띄우기 안내") {
                sheetCoordinator?.pushOverlay(id: "pairing-relaunch-guide")
                showingRelaunchGuide = true
            }
            .buttonStyle(SurfaceSecondaryButtonStyle())
            .accessibilityIdentifier("pairing-relaunch-guide-button")
        }
    }

    private func relaunchGuide(palette: AgentFlowPalette) -> some View {
        NaraOverlay(
            title: "코드 다시 띄우기",
            onDismiss: {
                showingRelaunchGuide = false
                sheetCoordinator?.popOverlay(id: "pairing-relaunch-guide")
            }
        ) {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                    ForEach(Array([
                        "데스크톱의 Nara에서 설정의 기기 연결 화면을 엽니다.",
                        "기존 QR의 유효 시간이 지났거나 이미 사용했다면 QR을 새로 띄웁니다.",
                        "이 기기에서 새 QR을 읽거나 연결 주소를 붙여 넣고, 데스크톱에 뜬 코드와 화면의 코드를 대조합니다."
                    ].enumerated()), id: \.offset) { index, text in
                        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u3) {
                            Text("\(index + 1)").font(AgentFlowFont.mono.weight(.bold)).foregroundStyle(palette.fg3)
                            Text(text).font(AgentFlowFont.body).foregroundStyle(palette.fg)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
                .padding(.horizontal, AgentFlowSpace.u4)
                .padding(.top, AgentFlowSpace.u4)
                .padding(.bottom, AgentFlowLayout.sheetBottomClearance)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("pairing-relaunch-guide-overlay")
    }

    private func failureCard(_ reason: PairingFailureReason) -> some View {
        NaraNote(message: reason.titleKo, reason: reason.detailKo, tone: .failed)
        .accessibilityElement(children: .combine)
    }
}

/// Devices the connected Desk knows about, with revoke.
struct DeviceListSection: View {
    let connection: ConnectionStore

    var body: some View {
        DeviceListSectionView(slice: DeviceListSlice(state: connection.state))
            .equatable()
            .id("device-list-section")
            .onAppear { connection.send(.loadDevices) }
    }
}

public struct DeviceRowModel: Identifiable, Sendable, Equatable {
    public let id: String
    public let title: String
    public let scopeLabel: String?
    public let lastSeenAt: Date?
    public let isCurrent: Bool

    public init(id: String, title: String, scopeLabel: String?, lastSeenAt: Date?, isCurrent: Bool) {
        self.id = id
        self.title = title
        self.scopeLabel = scopeLabel
        self.lastSeenAt = lastSeenAt
        self.isCurrent = isCurrent
    }

    public init(device: PairedDevice) {
        self.id = device.id
        self.title = device.isCurrent ? "이 기기 · \(device.label)" : device.label
        self.scopeLabel = device.scopeLabel
        self.lastSeenAt = device.lastSeenAt
        self.isCurrent = device.isCurrent
    }
}

public struct DeviceListSlice: Sendable, Equatable {
    public let devices: [DeviceRowModel]
    public let devicesError: String?
    public let pushNotice: String?

    public init(devices: [DeviceRowModel], devicesError: String?, pushNotice: String?) {
        self.devices = devices
        self.devicesError = devicesError
        self.pushNotice = pushNotice
    }

    public init(state: ConnectionState) {
        self.devices = state.devices.map(DeviceRowModel.init)
        self.devicesError = state.devicesError
        self.pushNotice = Self.pushLine(serverPush: state.serverPush, registration: state.pushRegistration)
    }

    static func pushLine(serverPush: ServerPushStatus?, registration: PushRegistrationStatus) -> String? {
        guard let push = serverPush else { return nil }
        if !push.apns { return "이 Nara는 푸시를 보내도록 설정되어 있지 않아 알림은 앱을 열었을 때만 옵니다." }
        switch registration {
        case .registered: return "푸시 주소를 Nara에 등록했습니다."
        case .failed(let message): return "푸시 주소를 등록하지 못했습니다: \(message)"
        case .notRegistered: return "이 기기의 푸시 주소는 아직 Nara에 등록되지 않았습니다."
        }
    }
}

struct DeviceListSectionView: View, Equatable {
    let slice: DeviceListSlice

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.slice == rhs.slice
    }

    var body: some View {
        DeviceListSectionContent(slice: slice)
    }
}

private struct DeviceListSectionContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let slice: DeviceListSlice

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("device-list")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "이 데스크톱에 연결된 기기")
            if let error = slice.devicesError {
                RefusalNoticeBanner(title: "기기 목록을 불러오지 못했습니다", detail: error)
            } else if slice.devices.isEmpty {
                EmptyStateCard(title: "기기 목록이 비어 있습니다", detail: "서버가 알려 준 기기가 없습니다.")
            }
            ForEach(slice.devices) { row in
                DeviceRowView(row: row)
                    .equatable()
            }
            if let push = slice.pushNotice {
                Text(push)
                    .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
            }
            Text("이 기기는 설정에서 연결을 해제할 수 있습니다. 다른 기기는 데스크톱에서만 해제할 수 있습니다.")
                .font(AgentFlowFont.xxs).foregroundStyle(palette.fg3)
        }
    }
}

private struct DeviceRowView: View, Equatable {
    let row: DeviceRowModel

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.row == rhs.row
    }

    var body: some View {
        DeviceRowContent(row: row)
    }
}

private struct DeviceRowContent: View {
    @Environment(\.colorScheme) private var colorScheme
    #if DEBUG
    @Environment(\.settingsBodyObserver) private var bodyObserver
    #endif
    let row: DeviceRowModel

    var body: some View {
        #if DEBUG
        let _ = bodyObserver?.onEvaluate("device-row:\(row.id)")
        #endif
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        HStack {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                Text(row.title)
                    .font(AgentFlowFont.ui.weight(.semibold)).foregroundStyle(palette.fg)
                if let scope = row.scopeLabel {
                    Text(scope)
                        .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg2)
                }
                if let lastSeenAt = row.lastSeenAt {
                    Text("마지막 접속 \(RelativeAge.label(from: lastSeenAt, now: Date()))")
                        .font(AgentFlowFont.monoSmall).foregroundStyle(palette.fg3)
                }
            }
            Spacer(minLength: 0)
            if row.isCurrent {
                KindTag("현재")
            }
        }
        .padding(AgentFlowSpace.u3)
        .agentFlowCard()
    }
}
