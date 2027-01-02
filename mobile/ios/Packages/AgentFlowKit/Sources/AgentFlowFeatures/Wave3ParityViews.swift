import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct ChannelPairingsSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    @State private var overview: ChannelPairingsOverview?
    @State private var isLoading = false
    @State private var errorMessage: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "채널 연결 상태")
            if let errorMessage {
                RefusalNoticeBanner(title: "채널 연결을 불러오지 못했습니다", detail: errorMessage)
            }
            if isLoading && overview == nil {
                ProgressView("채널 연결 확인 중")
            } else if let overview {
                let active = overview.activePairings()
                let pending = overview.pendingPairings()
                let expired = overview.expiredPairings()
                let revoked = overview.revokedPairings()
                let expiredPending = overview.expiredPending()
                if active.isEmpty && pending.isEmpty && expired.isEmpty && revoked.isEmpty && expiredPending.isEmpty {
                    EmptyStateCard(
                        title: "등록된 채널 연결이 없습니다",
                        detail: "새 채널 연결 요청과 승인은 데스크톱에서 진행하세요."
                    )
                } else {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        if !active.isEmpty {
                            Text("연결됨 (\(active.count))").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg2)
                            ForEach(active) { row in
                                pairedRow(row, status: .connected, palette: palette)
                            }
                        }
                        if !pending.isEmpty {
                            Text("대기 중 (\(pending.count))").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg2)
                            ForEach(pending) { row in
                                pendingRow(row, status: .pending, palette: palette)
                            }
                        }
                        if !expired.isEmpty || !expiredPending.isEmpty {
                            Text("만료됨 (\(expired.count + expiredPending.count))").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg3)
                            ForEach(expired) { row in
                                pairedRow(row, status: .expired, palette: palette)
                            }
                            ForEach(expiredPending) { row in
                                pendingRow(row, status: .expired, palette: palette)
                            }
                        }
                        if !revoked.isEmpty {
                            Text("철회됨 (\(revoked.count))").font(AgentFlowFont.xxs.weight(.semibold)).foregroundStyle(palette.fg3)
                            ForEach(revoked) { row in
                                pairedRow(row, status: .revoked, palette: palette)
                            }
                        }
                    }
                }
                Text("모바일에서는 연결 상태만 조회합니다. 연결 요청과 승인은 데스크톱에서만 허용됩니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        .task(id: scope) {
            await load(expectedScope: scope)
        }
    }

    private func pairedRow(_ row: PairedChannelSummary, status: ChannelPairingStatus, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack {
                Text(row.displayName.isEmpty ? row.senderId : row.displayName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                KindTag(status.localizedLabelKo)
            }
            Text("\(UserFacingCopy.channelName(row.provider)) · 권한 \(row.scopes.map(UserFacingCopy.channelScopeLabelKo).joined(separator: ", "))")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text("만료: \(UserFacingCopy.formatIsoDateTimeKo(row.expiresAt))")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func pendingRow(_ row: PendingChannelPairingSummary, status: ChannelPairingStatus, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
            HStack {
                Text(row.displayName.isEmpty ? row.senderId : row.displayName)
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: AgentFlowSpace.u2)
                KindTag(status.localizedLabelKo)
            }
            Text("\(UserFacingCopy.channelName(row.provider)) · 요청 권한 \(row.requestedScopes.map(UserFacingCopy.channelScopeLabelKo).joined(separator: ", "))")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
            Text("만료: \(UserFacingCopy.formatIsoDateTimeKo(row.expiresAt))")
                .font(AgentFlowFont.monoSmall)
                .foregroundStyle(palette.fg3)
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace?.wave3ParityClient() else {
            overview = nil
            errorMessage = nil
            return
        }
        isLoading = true
        errorMessage = nil
        defer { isLoading = false }
        do {
            let loaded = try await client.fetchChannelPairings()
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = loaded
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = nil
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "채널 연결 정보를 불러오지 못했습니다."
        }
    }
}

struct ImageEnginesSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    var projectId: String? = nil
    @State private var overview: ImageEngineOverview?
    @State private var isLoading = false
    @State private var errorMessage: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "이미지 엔진 상태")
            if let errorMessage {
                RefusalNoticeBanner(title: "이미지 엔진 상태를 불러오지 못했습니다", detail: errorMessage)
            }
            if isLoading && overview == nil {
                ProgressView("이미지 엔진 확인 중")
            } else if let overview {
                KeyValueCard(rows: [
                    ("활성 엔진", overview.active.engine ?? "없음"),
                    ("오늘 생성", "\(overview.usage.total) / \(overview.dailyCap)장"),
                    ("기준 날짜", overview.usage.date)
                ])
                if let reason = overview.active.reason, !reason.isEmpty {
                    Text(reason)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                VStack(spacing: AgentFlowSpace.u2) {
                    ForEach(overview.engines) { engine in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            HStack {
                                Text(engine.label)
                                    .font(AgentFlowFont.ui.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: AgentFlowSpace.u2)
                                KindTag(engine.isSelectable ? "사용 가능" : "사용 불가")
                            }
                            Text("기본 모델: \(engine.defaultModel)")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                            if let reason = engine.reason, !reason.isEmpty {
                                Text(reason)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(engine.available ? palette.fg2 : palette.failed)
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }
            }
        }
        .task(id: "\(scope.hashValue)-\(projectId ?? "")") {
            await load(expectedScope: scope)
        }
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace?.wave3ParityClient() else {
            overview = nil
            errorMessage = nil
            return
        }
        isLoading = true
        errorMessage = nil
        defer { isLoading = false }
        do {
            let loaded = try await client.fetchImageEngines(projectId: projectId)
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = loaded
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = nil
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "이미지 엔진 정보를 불러오지 못했습니다."
        }
    }
}

struct UsageSettingsSectionView: View {
    private enum Field: Hashable {
        case timezone
        case warnPercent
    }

    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    var hasShellConnectionBanner: Bool = false
    @State private var preferences: UsagePreferences?
    @State private var timezoneDraft = ""
    @State private var warnPercentDraft = ""
    @State private var isLoading = false
    @State private var isSaving = false
    @State private var errorMessage: String?
    @State private var errorIsLocalValidation = false
    @State private var statusMessage: String?
    @FocusState private var focusedField: Field?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        let canEdit = Wave3ParityPolicy.canSaveUsageSettings(scope: connection.state.activeProfile?.scope)
            && connection.state.canEditWorkspace
        let isInputLocked = !canEdit || isSaving
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            SectionHeading(text: "사용량 · 예산 설정")
            if let errorMessage, errorIsLocalValidation || !hasShellConnectionBanner {
                RefusalNoticeBanner(title: "사용량 설정 오류", detail: errorMessage)
            }
            if let statusMessage {
                InlineNotice(tone: .done, icon: "checkmark.circle", title: "저장됨", detail: statusMessage)
            }
            if isLoading && preferences == nil {
                ProgressView("사용량 설정 불러오는 중")
            } else if let preferences {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    TextField(
                        "시간대 (예: Asia/Seoul)",
                        text: SafeTextInput.binding($timezoneDraft, isLocked: isInputLocked)
                    )
                    .textFieldStyle(.roundedBorder)
                    .focused($focusedField, equals: .timezone)
                    .safeTextInputLocked(isInputLocked, isFocused: focusedField == .timezone) {
                        if focusedField == .timezone { focusedField = nil }
                    }
                    TextField(
                        "한도 경고 비율 (1~100)",
                        text: SafeTextInput.binding($warnPercentDraft, isLocked: isInputLocked)
                    )
                    .textFieldStyle(.roundedBorder)
                    .focused($focusedField, equals: .warnPercent)
                    .safeTextInputLocked(isInputLocked, isFocused: focusedField == .warnPercent) {
                        if focusedField == .warnPercent { focusedField = nil }
                    }
                    KeyValueCard(rows: [
                        ("등록 예산", "\((preferences.settings.budgets ?? []).count)건"),
                        ("사용자 가격표", "\((preferences.settings.prices ?? []).count)건"),
                        ("기본 가격표", "\(preferences.bundledPrices.count)건")
                    ])
                    if canEdit {
                        Button(isSaving ? "저장 중..." : "사용량 설정 저장") {
                            focusedField = nil
                            Task { await save(expectedScope: scope) }
                        }
                        .buttonStyle(AchromaticPrimaryButtonStyle(fillsWidth: false))
                        .disabled(isSaving)
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("usage-settings-save")
                    } else {
                        InlineNotice(
                            tone: .failed,
                            icon: "lock",
                            title: "읽기 전용 연결",
                            detail: "사용량 설정을 변경하려면 표준 권한 연결이 필요합니다."
                        )
                    }
                }
                .padding(AgentFlowSpace.u3)
                .agentFlowCard()
                .onChange(of: isInputLocked, initial: true) { _, locked in
                    if SafeTextInput.shouldClearFocus(isLocked: locked) {
                        focusedField = nil
                    }
                }
            } else {
                Text("호스트에 연결하면 사용량 설정을 확인하고 수정할 수 있습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
        }
        .task(id: scope) {
            await load(expectedScope: scope)
        }
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace?.wave3ParityClient() else {
            preferences = nil
            errorMessage = nil
            errorIsLocalValidation = false
            return
        }
        isLoading = true
        errorMessage = nil
        errorIsLocalValidation = false
        statusMessage = nil
        defer { isLoading = false }
        do {
            let loaded = try await client.fetchUsageSettings()
            guard DirectoryScope(connection.state) == expectedScope else { return }
            preferences = loaded
            timezoneDraft = loaded.settings.timezone ?? ""
            warnPercentDraft = loaded.settings.rateLimitWarnPercent.map(String.init) ?? ""
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            preferences = nil
            errorIsLocalValidation = false
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "사용량 설정을 불러오지 못했습니다."
        }
    }

    @MainActor
    private func save(expectedScope: DirectoryScope) async {
        guard let current = preferences,
              let client = connection.state.workspace?.wave3ParityClient() else { return }
        let trimmedTz = timezoneDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let trimmedPct = warnPercentDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        let parsedPct: Int?
        if trimmedPct.isEmpty {
            parsedPct = nil
        } else if let value = Int(trimmedPct), (1...100).contains(value) {
            parsedPct = value
        } else {
            statusMessage = nil
            errorIsLocalValidation = true
            errorMessage = "한도 경고 비율은 1~100 사이 정수여야 합니다."
            return
        }
        let editedTimezone = trimmedTz.isEmpty ? nil : trimmedTz
        if let editedTimezone, editedTimezone.count > 128 {
            statusMessage = nil
            errorIsLocalValidation = true
            errorMessage = "시간대 값은 128자 이내여야 합니다."
            return
        }
        isSaving = true
        errorMessage = nil
        errorIsLocalValidation = false
        statusMessage = nil
        defer { isSaving = false }
        do {
            let latest = try await client.fetchUsageSettings()
            guard DirectoryScope(connection.state) == expectedScope else { return }
            let merged = UsageSettingsMerger.mergeEditedHeaderFields(
                latest: latest.settings,
                baseline: current.settings,
                editedTimezone: editedTimezone,
                editedRateLimitWarnPercent: parsedPct
            )
            let saved = try await client.saveUsageSettings(merged.payload)
            guard DirectoryScope(connection.state) == expectedScope else { return }
            preferences = saved
            timezoneDraft = saved.settings.timezone ?? ""
            warnPercentDraft = saved.settings.rateLimitWarnPercent.map(String.init) ?? ""
            statusMessage = merged.preservedConcurrentChanges
                ? "사용량 설정을 저장했습니다. 다른 기기에서 변경된 예산·가격표는 유지했습니다."
                : "사용량 설정을 저장했습니다."
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            switch error {
            case DomainError.invalidInput:
                errorIsLocalValidation = true
            case DomainError.serverRefused(let code, _) where code == "invalid_usage_settings":
                errorIsLocalValidation = true
            default:
                errorIsLocalValidation = false
            }
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "사용량 설정을 저장하지 못했습니다."
        }
    }
}

struct HostSetupStatusSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    var capabilities: PhaseBServerCapabilities? = nil
    var hostMode: HostMode? = nil
    @State private var status: HostSetupStatus?
    @State private var isLoading = false
    @State private var errorMessage: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        let readiness = RemoteReadinessEvaluator.evaluate(
            hasHost: !connection.state.profiles.isEmpty,
            isOffline: connection.state.activeProfile == nil || connection.state.health?.ok == false,
            offlineReason: connection.state.errorMessage,
            hostMode: hostMode,
            requiresRepair: connection.state.requiresRepair,
            setupQueryError: errorMessage,
            setupCompleted: status?.setupCompleted
        )
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack {
                SectionHeading(text: "호스트 준비 상태")
                Spacer(minLength: AgentFlowSpace.u2)
                Button(isLoading ? "확인 중..." : "다시 점검") {
                    Task { await load(refresh: true, expectedScope: scope) }
                }
                .font(AgentFlowFont.ui.weight(.medium))
                .frame(minHeight: AgentFlowLayout.controlMinHeight)
                .contentShape(Rectangle())
                .disabled(isLoading || connection.state.workspace == nil)
                .accessibilityIdentifier("setup-status-refresh")
            }
            if readiness.stepNumber < 8 {
                NaraNote(
                    message: readiness.titleKo,
                    reason: readiness.detailKo,
                    tone: .warning
                )
                .accessibilityIdentifier("setup-readiness-note")
            }
            if let capabilities {
                let encryptedSupported = capabilities.supportsRemoteEncrypted
                NaraNote(
                    message: encryptedSupported ? "암호화 원격 중계(E2EE) 지원" : "암호화 원격 중계(E2EE) 미개방",
                    reason: encryptedSupported
                        ? "이 서버에서 remote.encrypted 기능이 열려 있어요."
                        : (capabilities.remoteEncryptedUnavailableReason ?? "서버 capabilities.items[\"remote.encrypted\"]가 비활성화되어 있어요."),
                    tone: .neutral
                )
                .accessibilityIdentifier("setup-remote-encrypted-gate")
            }
            if let errorMessage {
                RefusalNoticeBanner(title: "준비 상태를 확인하지 못했습니다", detail: errorMessage)
            }
            if isLoading && status == nil {
                ProgressView("호스트 상태 점검 중")
            } else if let status {
                KeyValueCard(rows: [
                    ("전체 준비", status.isVerifiedReady ? "준비 완료" : "조치 필요"),
                    ("설정 완료", status.setupCompleted ? "예" : "아니오"),
                    ("점검 시각", UserFacingCopy.formatIsoDateTimeKo(status.checkedAt))
                ])
                ForEach(status.checks) { check in
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        HStack {
                            Text(check.label)
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            Spacer(minLength: AgentFlowSpace.u2)
                            KindTag(check.loginStatusLabelKo)
                        }
                        Text(check.message)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                        if let fix = check.fix, !fix.command.isEmpty {
                            Text("권장 명령(자동 실행 안 함): \(fix.command)")
                                .font(AgentFlowFont.monoSmall)
                                .foregroundStyle(palette.fg3)
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                }
                if !status.warnings.isEmpty {
                    ForEach(status.warnings) { warning in
                        InlineNotice(tone: .needs, icon: "exclamationmark.triangle", title: "안내", detail: warning.message)
                    }
                }
            }
        }
        .task(id: scope) {
            await load(refresh: false, expectedScope: scope)
        }
    }

    @MainActor
    private func load(refresh: Bool, expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace?.wave3ParityClient() else {
            status = nil
            errorMessage = nil
            return
        }
        isLoading = true
        errorMessage = nil
        defer { isLoading = false }
        do {
            let loaded = try await client.fetchSetupStatus(refresh: refresh)
            guard DirectoryScope(connection.state) == expectedScope else { return }
            status = loaded
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            status = nil
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "호스트 준비 상태를 불러오지 못했습니다."
        }
    }
}

struct SettingsSignOutGate: View {
    @Environment(\.colorScheme) private var colorScheme
    let connection: ConnectionStore
    @State private var confirmingSignOut = false

    var body: some View {
        let hasProfile = connection.state.activeProfile != nil
        let isSigningOut = connection.state.isSigningOut
        if Wave3ParityPolicy.canSignOut(hasActiveProfile: hasProfile) {
            let palette = AgentFlowPalette.resolved(for: colorScheme)
            VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                Button(isSigningOut ? "로그아웃 중..." : "현재 호스트 로그아웃") {
                    guard !isSigningOut else { return }
                    confirmingSignOut = true
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(isSigningOut)
                .accessibilityIdentifier("settings-sign-out-button")
                Text("서버에 로그아웃을 요청하고 확인 응답을 받으면 이 기기의 로컬 연결 정보를 지웁니다. 읽기 전용 연결에서도 실행할 수 있습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
            }
            .alert("현재 호스트에서 로그아웃할까요?", isPresented: $confirmingSignOut) {
                Button("로그아웃") {
                    guard !connection.state.isSigningOut else { return }
                    connection.send(.signOutThisDevice)
                }
                Button("취소", role: .cancel) {}
            }
        }
    }
}

struct HarnessProgressSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    let connection: ConnectionStore
    var projectId: String? = nil
    var provider: String? = nil
    @State private var overview: HarnessProgressOverview?
    @State private var isLoading = false
    @State private var errorMessage: String?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let scope = DirectoryScope(connection.state)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            HStack {
                SectionHeading(text: "실행 진행 상황")
                Spacer(minLength: AgentFlowSpace.u2)
                Button(isLoading ? "조회 중..." : "새로고침") {
                    Task { await load(expectedScope: scope) }
                }
                .disabled(isLoading || connection.state.workspace == nil)
                .accessibilityIdentifier("harness-progress-refresh")
            }
            if let errorMessage {
                RefusalNoticeBanner(title: "실행 진행 상황을 불러오지 못했습니다", detail: errorMessage)
            }
            if isLoading && overview == nil {
                ProgressView("실행 진행 상황 조회 중")
            } else if let overview {
                if overview.runs.isEmpty {
                    EmptyStateCard(
                        title: "진행 중인 실행이 없습니다",
                        detail: "원장·세션·봇 실행이 시작되면 이곳에 상태가 표시됩니다."
                    )
                } else {
                    ForEach(overview.runs) { run in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            HStack {
                                Text(run.runId)
                                    .font(AgentFlowFont.monoSmall.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                Spacer(minLength: AgentFlowSpace.u2)
                                KindTag(run.source.localizedLabelKo)
                            }
                            Text("\(ComposerModelFormatters.providerDisplayName(run.provider, providers: providers)) · \(UserFacingCopy.runStateLabelKo(run.state)) · \(run.connected ? "연결됨" : "비연결")")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg2)
                            if let model = run.model, !model.isEmpty {
                                Text("모델: \(model)")
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(palette.fg3)
                            }
                            if let observed = run.lastObservedAt {
                                Text("최근 관측: \(UserFacingCopy.formatDateTimeKo(observed, dateStyle: .abbreviated))")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }
            }
        }
        .task(id: "\(scope.hashValue)-\(projectId ?? "")-\(provider ?? "")") {
            await load(expectedScope: scope)
        }
    }

    @MainActor
    private func load(expectedScope: DirectoryScope) async {
        guard let client = connection.state.workspace?.wave3ParityClient() else {
            overview = nil
            errorMessage = nil
            return
        }
        isLoading = true
        errorMessage = nil
        defer { isLoading = false }
        do {
            let loaded = try await client.listHarnessProgress(projectId: projectId, provider: provider)
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = loaded
        } catch {
            guard DirectoryScope(connection.state) == expectedScope else { return }
            overview = nil
            errorMessage = (error as? DomainError)?.userFacingMessageKo ?? "실행 진행 상황을 불러오지 못했습니다."
        }
    }
}
