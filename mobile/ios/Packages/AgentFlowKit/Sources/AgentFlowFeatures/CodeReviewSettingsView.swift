import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@MainActor
@Observable
public final class CodeReviewSettingsViewModel {
    public private(set) var context: ReviewWorkspaceContext?
    public private(set) var selectedProjectId: String = ""
    public private(set) var status: ReviewStatus?
    public private(set) var draftOverrideProjectId: String?
    public private(set) var draftOverride: ReviewPolicyDraft?
    public private(set) var isLoadingContext = false
    public private(set) var isLoadingStatus = false
    public private(set) var isSaving = false
    public private(set) var loadError: String?
    public private(set) var policyError: FormattedReviewPolicyError?
    public private(set) var saveSuccessMessage: String?
    public var pendingFloorConfirmation: ReviewFloor?
    public var canEditWorkspace: Bool
    public private(set) var providers = ProviderDirectory()

    private var contextSeq = 0
    private var statusSeq = 0
    private var mutationSeq = 0

    public init(canEditWorkspace: Bool = true) {
        self.canEditWorkspace = canEditWorkspace
    }

    public var projects: [ReviewProjectOption] {
        context?.projects ?? []
    }

    public var accounts: [ReviewAccountRecord] {
        context?.accounts ?? []
    }

    public var rateWindows: [ReviewRateLimitWindow] {
        context?.rateWindows ?? []
    }

    public var isProjectHeld: Bool {
        context?.isProjectHeld(selectedProjectId) == true
    }

    public var activeRunSlots: [ReviewRunSlotSignal] {
        context?.activeRunSlots(for: selectedProjectId) ?? []
    }

    public var baselineDraft: ReviewPolicyDraft? {
        guard let status else { return nil }
        return ReviewPolicyLogic.draft(from: status, accounts: accounts, providers: providers)
    }

    public var activeDraft: ReviewPolicyDraft? {
        if let draftOverride, draftOverrideProjectId == selectedProjectId {
            return draftOverride
        }
        return baselineDraft
    }

    public var isDirty: Bool {
        guard let activeDraft, let baselineDraft else { return false }
        return activeDraft != baselineDraft
    }

    public var accountBlockers: [String] {
        guard let status, let activeDraft else { return [] }
        return ReviewPolicyLogic.accountBlockers(draft: activeDraft, status: status, providers: providers)
    }

    public var lockReasons: [String] {
        guard let status else { return [] }
        return ReviewPolicyLogic.lockReasons(status: status)
    }

    public var subscriptionSummary: ReviewSubscriptionSummary? {
        guard let status else { return nil }
        return ReviewPolicyLogic.subscriptionSummary(usableAccountCount: status.usableAccountTotal)
    }

    public var canEditPolicy: Bool {
        ReviewPolicyLogic.canEditPolicy(
            status: status,
            canEditWorkspace: canEditWorkspace,
            isSaving: isSaving
        )
    }

    public var canEditFloor: Bool {
        ReviewPolicyLogic.canEditFloor(
            status: status,
            canEditWorkspace: canEditWorkspace,
            isSaving: isSaving
        )
    }

    public var canSave: Bool {
        ReviewPolicyLogic.canSaveDraft(
            status: status,
            draft: activeDraft,
            baseline: baselineDraft,
            canEditWorkspace: canEditWorkspace,
            isSaving: isSaving,
            isLoadingStatus: isLoadingStatus,
            providers: providers
        )
    }

    public func syncProviders(_ providers: ProviderDirectory) {
        self.providers = providers
    }

    public func syncConnection(canEditWorkspace: Bool) {
        self.canEditWorkspace = canEditWorkspace
    }

    public func resetForConnectionChange(canEditWorkspace: Bool) {
        contextSeq += 1
        statusSeq += 1
        mutationSeq += 1
        self.canEditWorkspace = canEditWorkspace
        context = nil
        selectedProjectId = ""
        status = nil
        clearDraftOverride()
        isLoadingContext = false
        isLoadingStatus = false
        isSaving = false
        loadError = nil
        policyError = nil
        saveSuccessMessage = nil
        pendingFloorConfirmation = nil
    }

    public func loadInitial(client: any ReviewConfigClientProtocol) async {
        contextSeq += 1
        statusSeq += 1
        mutationSeq += 1
        let seq = contextSeq
        isLoadingContext = true
        isLoadingStatus = false
        isSaving = false
        pendingFloorConfirmation = nil
        loadError = nil
        policyError = nil
        saveSuccessMessage = nil
        do {
            let loadedContext = try await client.loadWorkspaceContext()
            guard seq == contextSeq else { return }
            context = loadedContext
            isLoadingContext = false
            guard loadedContext.parallelReviewAvailable else {
                status = nil
                selectedProjectId = ""
                clearDraftOverride()
                return
            }
            let targetId: String
            if !selectedProjectId.isEmpty, loadedContext.projects.contains(where: { $0.id == selectedProjectId }) {
                targetId = selectedProjectId
            } else {
                targetId = loadedContext.projects.first?.id ?? ""
            }
            selectedProjectId = targetId
            guard !targetId.isEmpty else {
                status = nil
                clearDraftOverride()
                return
            }
            await fetchStatus(projectId: targetId, refresh: false, clearDraft: true, client: client)
        } catch {
            guard seq == contextSeq else { return }
            isLoadingContext = false
            loadError = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
            if status != nil {
                policyError = ReviewPolicyLogic.formatError(error)
            }
        }
    }

    public func selectProject(_ projectId: String, client: any ReviewConfigClientProtocol) async {
        guard projectId != selectedProjectId else { return }
        statusSeq += 1
        mutationSeq += 1
        selectedProjectId = projectId
        status = nil
        clearDraftOverride()
        loadError = nil
        policyError = nil
        saveSuccessMessage = nil
        pendingFloorConfirmation = nil
        isSaving = false
        guard !projectId.isEmpty else { return }
        await fetchStatus(projectId: projectId, refresh: false, clearDraft: true, client: client)
    }

    public func refresh(client: any ReviewConfigClientProtocol, clearDraft: Bool = false) async {
        guard !selectedProjectId.isEmpty else {
            await loadInitial(client: client)
            return
        }
        await fetchStatus(projectId: selectedProjectId, refresh: true, clearDraft: clearDraft, client: client)
    }

    private func fetchStatus(
        projectId: String,
        refresh: Bool,
        clearDraft: Bool,
        client: any ReviewConfigClientProtocol
    ) async {
        statusSeq += 1
        let seq = statusSeq
        isLoadingStatus = true
        loadError = nil
        saveSuccessMessage = nil
        do {
            let fetched = try await client.fetchReviewStatus(projectId: projectId, refresh: refresh)
            guard selectedProjectId == projectId, seq == statusSeq else { return }
            status = fetched
            isLoadingStatus = false
            if clearDraft {
                clearDraftOverride()
                policyError = nil
            }
        } catch {
            guard selectedProjectId == projectId, seq == statusSeq else { return }
            isLoadingStatus = false
            if status == nil {
                loadError = (error as? DomainError)?.userFacingMessageKo ?? error.localizedDescription
            } else {
                policyError = ReviewPolicyLogic.formatError(error)
            }
        }
    }

    public func setParallel(_ enabled: Bool) {
        guard status?.usableCount ?? 0 > 0 else { return }
        mutateDraft { draft in
            draft.parallel = enabled
        }
    }

    public func setMaxRounds(_ rounds: Int) {
        guard let status else { return }
        let clamped = max(status.resolvedMinRounds, min(status.resolvedMaxRounds, rounds))
        mutateDraft { draft in
            draft.maxRounds = clamped
        }
    }

    public func addSlot() {
        guard let status else { return }
        mutateDraft { draft in
            draft = ReviewPolicyLogic.addReviewerSlot(
                to: draft, status: status, accounts: accounts, providers: providers
            )
        }
    }

    public func removeSlot(at index: Int) {
        mutateDraft { draft in
            draft = ReviewPolicyLogic.removeReviewerSlot(from: draft, at: index)
        }
    }

    public func updateSlotPrimary(
        at index: Int,
        provider: String? = nil,
        accountId: String? = nil,
        model: String?? = nil,
        effort: String?? = nil
    ) {
        guard let status else { return }
        mutateDraft { draft in
            draft = ReviewPolicyLogic.updateSlotPrimary(
                in: draft,
                at: index,
                provider: provider,
                accountId: accountId,
                model: model,
                effort: effort,
                status: status,
                accounts: accounts,
                providers: providers
            )
        }
    }

    public func addBackup(slotIndex: Int) {
        guard let status else { return }
        mutateDraft { draft in
            draft = ReviewPolicyLogic.addSlotBackup(
                to: draft,
                slotIndex: slotIndex,
                status: status,
                accounts: accounts,
                providers: providers
            )
        }
    }

    public func updateBackup(
        slotIndex: Int,
        backupIndex: Int,
        provider: String? = nil,
        accountId: String? = nil,
        model: String?? = nil,
        effort: String?? = nil
    ) {
        guard let status else { return }
        mutateDraft { draft in
            draft = ReviewPolicyLogic.updateSlotBackup(
                in: draft,
                slotIndex: slotIndex,
                backupIndex: backupIndex,
                provider: provider,
                accountId: accountId,
                model: model,
                effort: effort,
                status: status,
                accounts: accounts,
                providers: providers
            )
        }
    }

    public func moveBackup(slotIndex: Int, backupIndex: Int, delta: Int) {
        mutateDraft { draft in
            draft = ReviewPolicyLogic.moveSlotBackup(
                in: draft,
                slotIndex: slotIndex,
                backupIndex: backupIndex,
                delta: delta
            )
        }
    }

    public func removeBackup(slotIndex: Int, backupIndex: Int) {
        mutateDraft { draft in
            draft = ReviewPolicyLogic.removeSlotBackup(
                from: draft,
                slotIndex: slotIndex,
                backupIndex: backupIndex
            )
        }
    }

    public func resetDraft() {
        clearDraftOverride()
        policyError = nil
        saveSuccessMessage = nil
    }

    public func requestFloorChange(_ floor: ReviewFloor) {
        guard canEditFloor else {
            if !canEditWorkspace {
                policyError = ReviewPolicyLogic.formatError(
                    DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 승인 하한을 바꿀 수 없습니다.")
                )
            }
            return
        }
        pendingFloorConfirmation = floor
    }

    public func savePolicy(client: any ReviewConfigClientProtocol) async {
        guard canEditWorkspace else {
            policyError = ReviewPolicyLogic.formatError(
                DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 코드 리뷰 정책을 저장할 수 없습니다.")
            )
            return
        }
        guard !selectedProjectId.isEmpty,
              let status,
              let draftSnapshot = activeDraft,
              status.supportsPolicyConfig,
              accountBlockers.isEmpty,
              !isSaving else { return }

        let targetProjectId = selectedProjectId
        statusSeq += 1
        mutationSeq += 1
        let seq = mutationSeq
        isLoadingStatus = false
        isSaving = true
        saveSuccessMessage = nil
        policyError = nil
        do {
            let payload = ReviewPolicyLogic.buildUpdatePayload(projectId: targetProjectId, draft: draftSnapshot)
            let response = try await client.updateReviewConfig(payload)
            guard selectedProjectId == targetProjectId, seq == mutationSeq else { return }
            self.status = response.status
            if draftOverrideProjectId == targetProjectId && draftOverride == draftSnapshot {
                clearDraftOverride()
            }
            saveSuccessMessage = "리뷰 정책을 저장했습니다."
            isSaving = false
        } catch {
            guard selectedProjectId == targetProjectId, seq == mutationSeq else { return }
            policyError = ReviewPolicyLogic.formatError(error)
            isSaving = false
        }
    }

    public func confirmFloorChange(
        _ targetFloor: ReviewFloor,
        client: any ReviewConfigClientProtocol
    ) async {
        pendingFloorConfirmation = nil
        guard canEditWorkspace else {
            policyError = ReviewPolicyLogic.formatError(
                DomainError.serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 승인 하한을 변경할 수 없습니다.")
            )
            return
        }
        guard !selectedProjectId.isEmpty,
              status?.supportsReviewConfig == true,
              !isSaving else { return }

        let targetProjectId = selectedProjectId
        statusSeq += 1
        mutationSeq += 1
        let seq = mutationSeq
        isLoadingStatus = false
        isSaving = true
        policyError = nil
        saveSuccessMessage = nil
        do {
            let response = try await client.setReviewFloor(
                UpdateReviewFloorRequest(projectId: targetProjectId, floor: targetFloor, confirm: true)
            )
            guard selectedProjectId == targetProjectId, seq == mutationSeq else { return }
            self.status = response.status
            saveSuccessMessage = "독립 승인 하한을 변경했습니다."
            isSaving = false
        } catch {
            guard selectedProjectId == targetProjectId, seq == mutationSeq else { return }
            policyError = ReviewPolicyLogic.formatError(error)
            isSaving = false
        }
    }

    private func mutateDraft(_ transform: (inout ReviewPolicyDraft) -> Void) {
        guard canEditPolicy, !selectedProjectId.isEmpty, let base = activeDraft else { return }
        var next = base
        transform(&next)
        saveSuccessMessage = nil
        draftOverrideProjectId = selectedProjectId
        draftOverride = next
    }

    private func clearDraftOverride() {
        draftOverrideProjectId = nil
        draftOverride = nil
    }
}

struct SettingsCodeReviewGate: View {
    let connection: ConnectionStore
    let clientOverride: (any ReviewConfigClientProtocol)?
    let onOpenAccounts: (() -> Void)?

    @State private var viewModel: CodeReviewSettingsViewModel

    init(
        connection: ConnectionStore,
        clientOverride: (any ReviewConfigClientProtocol)? = nil,
        onOpenAccounts: (() -> Void)? = nil
    ) {
        self.connection = connection
        self.clientOverride = clientOverride
        self.onOpenAccounts = onOpenAccounts
        self._viewModel = State(
            initialValue: CodeReviewSettingsViewModel(canEditWorkspace: connection.state.canEditWorkspace)
        )
    }

    var body: some View {
        let resolvedClient: (any ReviewConfigClientProtocol)? = clientOverride
            ?? connection.state.workspace?.reviewConfigClient()
        let connectionIdentity = "\(connection.state.activeProfile?.id ?? "none")|\(connection.state.pairingAttemptId)"
        Group {
            if let resolvedClient {
                CodeReviewSettingsView(
                    viewModel: viewModel,
                    client: resolvedClient,
                    onOpenAccounts: onOpenAccounts
                )
                .task(id: connectionIdentity) {
                    viewModel.resetForConnectionChange(canEditWorkspace: connection.state.canEditWorkspace)
                    await viewModel.loadInitial(client: resolvedClient)
                }
                .onChange(of: connection.state.canEditWorkspace) { _, editable in
                    viewModel.syncConnection(canEditWorkspace: editable)
                }
            } else {
                EmptyStateCard(
                    title: "연결된 Desk가 없습니다",
                    detail: "기기를 Desk에 연결하면 프로젝트별 코드 리뷰 정책을 확인하고 설정할 수 있습니다."
                )
            }
        }
    }
}

public struct CodeReviewSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.providerDirectory) private var providers
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Bindable private var viewModel: CodeReviewSettingsViewModel
    private let client: any ReviewConfigClientProtocol
    private let onOpenAccounts: (() -> Void)?

    public init(
        viewModel: CodeReviewSettingsViewModel,
        client: any ReviewConfigClientProtocol,
        onOpenAccounts: (() -> Void)? = nil
    ) {
        self.viewModel = viewModel
        self.client = client
        self.onOpenAccounts = onOpenAccounts
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
            if !viewModel.canEditWorkspace {
                InlineNotice(
                    tone: .idle,
                    icon: "lock",
                    title: "읽기 전용 연결",
                    detail: "읽기 전용 권한에서는 코드 리뷰 정책과 승인 하한을 조회만 할 수 있습니다."
                )
                .accessibilityIdentifier("code-review-readonly-banner")
            }

            if viewModel.isLoadingContext && viewModel.context == nil {
                loadingCard(text: "코드 리뷰 설정과 프로젝트 목록을 불러오는 중입니다.", palette: palette)
            } else if let loadError = viewModel.loadError, viewModel.status == nil {
                EmptyStateCard(
                    title: "코드 리뷰 설정을 불러오지 못했습니다",
                    detail: loadError,
                    actionTitle: "다시 시도"
                ) {
                    Task { await viewModel.loadInitial(client: client) }
                }
                .accessibilityIdentifier("code-review-load-error")
            } else if let context = viewModel.context, !context.parallelReviewAvailable {
                InlineNotice(
                    tone: .idle,
                    icon: "lock",
                    title: "병렬 코드 리뷰 설정이 아직 열려 있지 않습니다",
                    detail: "연결된 Desk에서 af.parallel_review 기능이 활성화되면 이 화면에서 프로젝트별 리뷰 정책을 구성할 수 있습니다."
                )
                .accessibilityIdentifier("code-review-capability-disabled")
            } else if viewModel.projects.isEmpty {
                EmptyStateCard(
                    title: "등록된 프로젝트가 없습니다",
                    detail: "프로젝트를 먼저 등록하면 코드 리뷰 정책과 리뷰어 슬롯을 구성할 수 있습니다.",
                    actionTitle: "새로고침"
                ) {
                    Task { await viewModel.loadInitial(client: client) }
                }
            } else {
                projectSection(palette: palette)

                if viewModel.isLoadingStatus && viewModel.status == nil {
                    loadingCard(text: "서버(af)에서 프로젝트 리뷰 정책을 확인하는 중입니다.", palette: palette)
                } else if let status = viewModel.status, let draft = viewModel.activeDraft {
                    summaryBanners(status: status, draft: draft, palette: palette)
                    executionSection(status: status, draft: draft, palette: palette)
                    lifecycleSection(status: status, palette: palette)
                    slotsSection(status: status, draft: draft, palette: palette)
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("code-review-settings")
        .onChange(of: providers, initial: true) { _, next in viewModel.syncProviders(next) }
        .confirmationDialog(
            viewModel.pendingFloorConfirmation == .single
                ? "독립 승인 하한을 단일(1)로 낮출까요?"
                : "독립 승인 하한을 교차 제공자(2)로 복구할까요?",
            isPresented: Binding(
                get: { viewModel.pendingFloorConfirmation != nil },
                set: { if !$0 { viewModel.pendingFloorConfirmation = nil } }
            ),
            titleVisibility: .visible,
            presenting: viewModel.pendingFloorConfirmation
        ) { targetFloor in
            Button("확인", role: targetFloor == .single ? .destructive : nil) {
                viewModel.pendingFloorConfirmation = nil
                Task { await viewModel.confirmFloorChange(targetFloor, client: client) }
            }
            .accessibilityIdentifier("code-review-floor-confirm-btn")
            Button("취소", role: .cancel) {
                viewModel.pendingFloorConfirmation = nil
            }
            .accessibilityIdentifier("code-review-floor-cancel-btn")
        } message: { targetFloor in
            Text(
                targetFloor == .single
                    ? "단일 하한은 이 프로젝트의 모든 워크플로에 적용되며 1개 제공자 승인만으로 통과 기준이 낮아집니다."
                    : "교차 제공자 하한은 서로 다른 제공자의 독립 승인 2건을 요구합니다."
            )
        }
    }

    private func loadingCard(text: String, palette: AgentFlowPalette) -> some View {
        HStack(spacing: AgentFlowSpace.u2_5) {
            ProgressView()
            Text(text)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(AgentFlowSpace.u4)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
    }

    private func projectSection(palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "프로젝트 및 정책 상태")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("저장소별 병렬 리뷰 정책을 서버(af)에서 직접 조회하고 수정합니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("대상 프로젝트")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    Picker(
                        "코드 리뷰 대상 프로젝트",
                        selection: Binding(
                            get: { viewModel.selectedProjectId },
                            set: { nextId in
                                Task { await viewModel.selectProject(nextId, client: client) }
                            }
                        )
                    ) {
                        ForEach(viewModel.projects) { project in
                            Text(project.name).tag(project.id)
                        }
                    }
                    .pickerStyle(.menu)
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
                    .accessibilityLabel("코드 리뷰 대상 프로젝트")
                    .accessibilityIdentifier("code-review-project-picker")
                }

                Button {
                    Task { await viewModel.refresh(client: client, clearDraft: false) }
                } label: {
                    Label(
                        viewModel.isLoadingStatus ? "불러오는 중…" : "서버에서 새로고침",
                        systemImage: "arrow.clockwise"
                    )
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(viewModel.selectedProjectId.isEmpty || viewModel.isLoadingStatus || viewModel.isSaving)
                .accessibilityIdentifier("code-review-refresh-btn")
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
    }

    @ViewBuilder
    private func summaryBanners(
        status: ReviewStatus,
        draft: ReviewPolicyDraft,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            if let summary = viewModel.subscriptionSummary {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                        StatusPill(text: summary.label, tone: summary.tone)
                        StatusPill(
                            text: "실제 동시성 \(status.resolvedEffectiveMaxParallel) (실행기 상한 \(status.resolvedRunnerMaxParallelCap))",
                            tone: .running
                        )
                        StatusPill(
                            text: "독립 제공자 \(status.resolvedIndependentProviderCount) / 정족수 \(status.required) (\(status.parsedFloor.shortLabelKo))",
                            tone: status.resolvedIndependentProviderCount >= status.required ? .done : .needs
                        )
                        if let revision = status.revision, !revision.isEmpty {
                            StatusPill(text: "판 \(revision)", tone: .idle)
                        }
                    }
                    Text(summary.summary)
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    if draft.slots.count == 1 {
                        Text("슬롯이 1개일 때는 병렬 켜짐 여부와 무관하게 실제 동시성 1로 실행됩니다.")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg2)
                            .fixedSize(horizontal: false, vertical: true)
                            .accessibilityIdentifier("code-review-single-slot-notice")
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("code-review-subscription-summary")

                if summary.tier == .zero {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        InlineNotice(
                            tone: .failed,
                            icon: "exclamationmark.triangle",
                            title: "사용 가능한 구독이 없습니다",
                            detail: "리뷰어 실행을 시작하려면 프로바이더 계정을 먼저 연결하세요."
                        )
                        if let onOpenAccounts {
                            Button("프로바이더 계정 연결", action: onOpenAccounts)
                                .buttonStyle(SurfaceSecondaryButtonStyle())
                                .accessibilityIdentifier("code-review-open-accounts-btn")
                        }
                    }
                }
            }

            if !status.supportsPolicyConfig {
                InlineNotice(
                    tone: .needs,
                    icon: "exclamationmark.triangle",
                    title: "구버전 kit에서는 계정별 확장 리뷰 정책을 저장할 수 없습니다",
                    detail: "프로젝트 kit가 afdesk/9를 지원해야 저장이 활성화됩니다. 구버전 kit에는 거짓 저장 성공을 표시하지 않습니다."
                )
                .accessibilityIdentifier("code-review-kit-locked-banner")
            }

            if !viewModel.lockReasons.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("잠금·제약 사유")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                    ForEach(Array(viewModel.lockReasons.enumerated()), id: \.offset) { _, reason in
                        Text("• \(reason)")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.sunk))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
                .accessibilityIdentifier("code-review-lock-reasons")
            }

            if status.stackConflict || viewModel.policyError?.isConflict == true {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    RefusalNoticeBanner(
                        title: viewModel.policyError?.isConflict == true
                            ? (viewModel.policyError?.title ?? "정책 충돌이 감지되었습니다")
                            : "스택별 리뷰 정책 충돌이 감지되었습니다",
                        detail: viewModel.policyError?.isConflict == true
                            ? (viewModel.policyError?.detail ?? "")
                            : "각 스택의 현재 값을 확인한 뒤 이 판으로 전체 정책을 다시 저장해야 합니다."
                    )
                    if !status.stackPolicies.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            ForEach(status.stackPolicies) { item in
                                Text("스택 \(item.stack): 병렬 \(item.policy.parallel ? "켜짐" : "꺼짐") · 최대 라운드 \(item.policy.maxRounds) · 슬롯 \(item.policy.slots.count)개")
                                    .font(AgentFlowFont.monoSmall)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(AgentFlowSpace.u2_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                    Button {
                        Task { await viewModel.refresh(client: client, clearDraft: true) }
                    } label: {
                        Label("최신 정책 다시 불러오기", systemImage: "arrow.clockwise")
                            .frame(maxWidth: .infinity)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(viewModel.isLoadingStatus || viewModel.isSaving)
                    .accessibilityIdentifier("code-review-reload-conflict-btn")
                }
                .accessibilityIdentifier("code-review-conflict-banner")
            }

            if let error = viewModel.policyError, !error.isConflict {
                RefusalNoticeBanner(
                    title: error.title,
                    detail: error.detail
                )
                .accessibilityIdentifier("code-review-error-banner")
            }

            if let success = viewModel.saveSuccessMessage {
                InlineNotice(
                    tone: .done,
                    icon: "checkmark.circle",
                    title: success
                )
                .accessibilityIdentifier("code-review-save-success")
            }
        }
    }

    private func executionSection(
        status: ReviewStatus,
        draft: ReviewPolicyDraft,
        palette: AgentFlowPalette
    ) -> some View {
        let roundOptions = Array(status.resolvedMinRounds...status.resolvedMaxRounds)
        let parallelHelp: String = {
            if !viewModel.canEditWorkspace {
                return "읽기 전용 연결에서는 병렬 여부를 바꿀 수 없습니다."
            }
            if !status.supportsPolicyConfig {
                return "afdesk/9 지원 kit에서만 전환할 수 있습니다."
            }
            if status.usableCount == 0 {
                return "사용 가능한 구독이 1개 이상일 때 선택할 수 있습니다."
            }
            if draft.slots.count <= 1 {
                return "병렬을 켜도 슬롯이 1개면 실제 동시성은 1입니다."
            }
            return "켜면 슬롯 수(\(draft.slots.count))와 실행기 상한(\(status.resolvedRunnerMaxParallelCap)) 중 작은 값으로 동시 실행합니다."
        }()

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "실행 방식 및 라운드·정족수")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Toggle(
                    isOn: Binding(
                        get: { draft.parallel },
                        set: { viewModel.setParallel($0) }
                    )
                ) {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                        Text("병렬 리뷰 실행")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        Text(parallelHelp)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .tint(palette.ember)
                .disabled(!viewModel.canEditPolicy || status.usableCount == 0)
                .frame(minHeight: 44)
                .accessibilityLabel("병렬 리뷰 켜기/끄기")
                .accessibilityIdentifier("code-review-parallel-toggle")

                Rectangle().fill(palette.line).frame(height: 1)

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                    Text("최대 리뷰 라운드")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text("리뷰어 슬롯 수(\(draft.slots.count)개)와 독립된 상한(\(status.resolvedMinRounds)~\(status.resolvedMaxRounds)라운드)입니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    Picker(
                        "최대 리뷰 라운드",
                        selection: Binding(
                            get: { draft.maxRounds },
                            set: { viewModel.setMaxRounds($0) }
                        )
                    ) {
                        ForEach(roundOptions, id: \.self) { rounds in
                            Text("\(rounds)라운드").tag(rounds)
                        }
                    }
                    .pickerStyle(.segmented)
                    .disabled(!viewModel.canEditPolicy)
                    .accessibilityLabel("최대 리뷰 라운드")
                    .accessibilityIdentifier("code-review-max-rounds-picker")
                }

                Rectangle().fill(palette.line).frame(height: 1)

                VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                    Text("독립 승인 정족수 하한")
                        .font(AgentFlowFont.ui.weight(.semibold))
                        .foregroundStyle(palette.fg)
                    Text(
                        status.parsedFloor == .single
                            ? "현재 단일 승인(1) 하한입니다. 교차 제공자 정족수(2)로 복구할 수 있습니다."
                            : "현재 교차 제공자 정족수(2) 하한입니다. 같은 제공자 계정 중복 승인은 1건으로만 집계됩니다."
                    )
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)

                    Button(
                        status.parsedFloor == .single
                            ? "교차 제공자(2)로 복구"
                            : "단일(1) 하한으로 낮추기"
                    ) {
                        let nextFloor: ReviewFloor = status.parsedFloor == .single ? .crossProvider : .single
                        viewModel.requestFloorChange(nextFloor)
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!viewModel.canEditFloor)
                    .accessibilityIdentifier("code-review-floor-toggle-btn")
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
        }
    }

    private func lifecycleSection(status: ReviewStatus, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "구독·계정별 한도 및 실행 상태")
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(status.units.enumerated()), id: \.element.id) { index, unit in
                    let badges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
                        unit: unit,
                        accounts: viewModel.accounts,
                        windows: viewModel.rateWindows,
                        projectHeld: viewModel.isProjectHeld,
                        activeRunSlots: viewModel.activeRunSlots,
                        providers: providers
                    )
                    let options = ReviewPolicyLogic.unitAccountOptions(
                        unit: unit, accounts: viewModel.accounts, providers: providers
                    )
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                        HStack(alignment: .firstTextBaseline, spacing: AgentFlowSpace.u2) {
                            Text(providers.name(for: unit.provider))
                                .font(AgentFlowFont.ui.weight(.semibold))
                                .foregroundStyle(palette.fg)
                            Text(
                                options.isEmpty
                                    ? "허용된 계정 없음"
                                    : "계정 \(options.map(\.label).joined(separator: ", "))"
                            )
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                        }
                        AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                            ForEach(badges) { badge in
                                StatusPill(text: badge.label, tone: badge.tone)
                            }
                        }
                        ForEach(badges.filter { $0.detail != nil }) { badge in
                            if let detail = badge.detail {
                                Text("\(badge.label): \(detail)")
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    if index < status.units.count - 1 {
                        Rectangle().fill(palette.line).frame(height: 1)
                    }
                }
            }
            .agentFlowCard()
            .accessibilityIdentifier("code-review-lifecycle-section")
        }
    }

    private func slotsSection(
        status: ReviewStatus,
        draft: ReviewPolicyDraft,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            SectionHeading(text: "리뷰어 슬롯 및 명시적 대체 순서")
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                Text("구성된 슬롯 \(draft.slots.count)개 · 자동 계정 순환 금지(명시된 대체 순서만 사용)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)

                Button {
                    viewModel.addSlot()
                } label: {
                    Label("리뷰어 슬롯 추가", systemImage: "plus")
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(SurfaceSecondaryButtonStyle())
                .disabled(!viewModel.canEditPolicy || status.units.isEmpty)
                .accessibilityIdentifier("code-review-slot-add-btn")

                if status.units.isEmpty {
                    Text("연결된 컴퓨터가 리뷰에 쓸 프로바이더를 보내지 않아 리뷰어를 더할 수 없습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("code-review-no-provider-notice")
                }

                ForEach(Array(draft.slots.enumerated()), id: \.element.id) { slotIndex, slot in
                    slotCard(status: status, draft: draft, slotIndex: slotIndex, slot: slot, palette: palette)
                }

                if !viewModel.accountBlockers.isEmpty {
                    InlineNotice(
                        tone: .needs,
                        icon: "exclamationmark.triangle",
                        title: "허용된 계정이 없는 프로바이더가 포함되어 있습니다",
                        detail: viewModel.accountBlockers.joined(separator: ", ")
                    )
                    .accessibilityIdentifier("code-review-account-blocked-banner")
                }

                if dynamicTypeSize.isAccessibilitySize {
                    VStack(spacing: AgentFlowSpace.u2) {
                        saveActionButtons
                    }
                } else {
                    HStack(spacing: AgentFlowSpace.u2) {
                        saveActionButtons
                    }
                }
            }
            .padding(AgentFlowSpace.u3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .agentFlowCard()
            .accessibilityIdentifier("code-review-slots-section")
        }
    }

    @ViewBuilder
    private var saveActionButtons: some View {
        Button("변경 취소") {
            viewModel.resetDraft()
        }
        .buttonStyle(SurfaceSecondaryButtonStyle())
        .disabled(!viewModel.isDirty || viewModel.isSaving)
        .accessibilityIdentifier("code-review-reset-btn")

        Button(viewModel.isSaving ? "저장 중…" : "정책 저장") {
            Task { await viewModel.savePolicy(client: client) }
        }
        .buttonStyle(AchromaticPrimaryButtonStyle())
        .disabled(!viewModel.canSave)
        .accessibilityIdentifier("code-review-save-btn")
    }

    private func slotCard(
        status: ReviewStatus,
        draft: ReviewPolicyDraft,
        slotIndex: Int,
        slot: ReviewPolicySlot,
        palette: AgentFlowPalette
    ) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u2_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                KindTag(slot.id)
                Text("주 리뷰어")
                    .font(AgentFlowFont.ui.weight(.semibold))
                    .foregroundStyle(palette.fg)
                Spacer(minLength: 0)
                Button {
                    viewModel.removeSlot(at: slotIndex)
                } label: {
                    Image(systemName: "trash")
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle((!viewModel.canEditPolicy || draft.slots.count <= 1) ? palette.fg4 : palette.failed)
                .disabled(!viewModel.canEditPolicy || draft.slots.count <= 1)
                .accessibilityLabel("\(slot.id) 슬롯 제거")
                .accessibilityIdentifier("code-review-slot-remove-\(slot.id)")
            }

            candidateSelectors(
                status: status,
                candidate: slot.primary,
                accessibilityPrefix: slot.id,
                onProviderChange: { viewModel.updateSlotPrimary(at: slotIndex, provider: $0) },
                onAccountChange: { viewModel.updateSlotPrimary(at: slotIndex, accountId: $0) },
                onModelChange: { viewModel.updateSlotPrimary(at: slotIndex, model: .some($0)) },
                onEffortChange: { viewModel.updateSlotPrimary(at: slotIndex, effort: .some($0)) },
                palette: palette
            )

            Rectangle().fill(palette.line).frame(height: 1)

            HStack(spacing: AgentFlowSpace.u2) {
                Text("대체 후보 순서 (\(slot.backups.count)개)")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg2)
                Spacer(minLength: 0)
                Button {
                    viewModel.addBackup(slotIndex: slotIndex)
                } label: {
                    Label("대체 추가", systemImage: "plus")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .frame(minHeight: 44)
                }
                .buttonStyle(.plain)
                .foregroundStyle((!viewModel.canEditPolicy || status.units.isEmpty) ? palette.fg4 : palette.accent)
                .disabled(!viewModel.canEditPolicy || status.units.isEmpty)
                .accessibilityLabel("\(slot.id) 대체 후보 추가")
                .accessibilityIdentifier("code-review-backup-add-\(slot.id)")
            }

            ForEach(Array(slot.backups.enumerated()), id: \.offset) { backupIndex, backup in
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    HStack(spacing: AgentFlowSpace.u1) {
                        KindTag("#\(backupIndex + 1)")
                        Spacer(minLength: 0)
                        iconActionButton(
                            systemName: "chevron.up",
                            label: "\(slot.id) 대체 \(backupIndex + 1) 위로 이동",
                            identifier: "code-review-backup-up-\(slot.id)-\(backupIndex)",
                            enabled: viewModel.canEditPolicy && backupIndex > 0,
                            tint: (viewModel.canEditPolicy && backupIndex > 0) ? palette.fg : palette.fg4
                        ) {
                            viewModel.moveBackup(slotIndex: slotIndex, backupIndex: backupIndex, delta: -1)
                        }
                        iconActionButton(
                            systemName: "chevron.down",
                            label: "\(slot.id) 대체 \(backupIndex + 1) 아래로 이동",
                            identifier: "code-review-backup-down-\(slot.id)-\(backupIndex)",
                            enabled: viewModel.canEditPolicy && backupIndex < slot.backups.count - 1,
                            tint: (viewModel.canEditPolicy && backupIndex < slot.backups.count - 1) ? palette.fg : palette.fg4
                        ) {
                            viewModel.moveBackup(slotIndex: slotIndex, backupIndex: backupIndex, delta: 1)
                        }
                        iconActionButton(
                            systemName: "trash",
                            label: "\(slot.id) 대체 \(backupIndex + 1) 삭제",
                            identifier: "code-review-backup-remove-\(slot.id)-\(backupIndex)",
                            enabled: viewModel.canEditPolicy,
                            tint: viewModel.canEditPolicy ? palette.failed : palette.fg4
                        ) {
                            viewModel.removeBackup(slotIndex: slotIndex, backupIndex: backupIndex)
                        }
                    }

                    candidateSelectors(
                        status: status,
                        candidate: backup,
                        accessibilityPrefix: "\(slot.id) 대체 \(backupIndex + 1)",
                        onProviderChange: {
                            viewModel.updateBackup(slotIndex: slotIndex, backupIndex: backupIndex, provider: $0)
                        },
                        onAccountChange: {
                            viewModel.updateBackup(slotIndex: slotIndex, backupIndex: backupIndex, accountId: $0)
                        },
                        onModelChange: {
                            viewModel.updateBackup(slotIndex: slotIndex, backupIndex: backupIndex, model: .some($0))
                        },
                        onEffortChange: {
                            viewModel.updateBackup(slotIndex: slotIndex, backupIndex: backupIndex, effort: .some($0))
                        },
                        palette: palette
                    )
                }
                .padding(AgentFlowSpace.u2_5)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).fill(palette.s1))
                .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).fill(palette.sunk))
        .overlay(RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous).strokeBorder(palette.line, lineWidth: AgentFlowBorder.hairline))
    }

    private func candidateSelectors(
        status: ReviewStatus,
        candidate: ReviewPolicyCandidate,
        accessibilityPrefix: String,
        onProviderChange: @escaping (String) -> Void,
        onAccountChange: @escaping (String) -> Void,
        onModelChange: @escaping (String?) -> Void,
        onEffortChange: @escaping (String?) -> Void,
        palette: AgentFlowPalette
    ) -> some View {
        let normalizedProvider = providers.key(for: candidate.provider)
        let matchedUnit = status.units.first(where: {
            providers.key(for: $0.provider) == normalizedProvider
        })
        let accountOptions = ReviewPolicyLogic.unitAccountOptions(
            unit: matchedUnit, accounts: viewModel.accounts, providers: providers
        )
        let modelOptions = ReviewPolicyLogic.models(for: candidate.provider, in: status, providers: providers)
        let effortOptions = ReviewPolicyLogic.efforts(
            for: candidate.provider, modelId: candidate.model, in: status, providers: providers
        )

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            pickerRow(title: "제공자", palette: palette) {
                Picker(
                    "\(accessibilityPrefix) 제공자",
                    selection: Binding(
                        get: { matchedUnit?.provider ?? candidate.provider },
                        set: { onProviderChange($0) }
                    )
                ) {
                    if matchedUnit == nil && !candidate.provider.isEmpty {
                        Text(providers.name(for: candidate.provider))
                            .tag(candidate.provider)
                    }
                    ForEach(status.units) { unit in
                        Text(providers.name(for: unit.provider))
                            .tag(unit.provider)
                    }
                }
                .pickerStyle(.menu)
                .disabled(!viewModel.canEditPolicy)
                .accessibilityLabel("\(accessibilityPrefix) 제공자")
            }

            pickerRow(title: "계정", palette: palette) {
                Picker(
                    "\(accessibilityPrefix) 계정",
                    selection: Binding(
                        get: { candidate.accountId },
                        set: { onAccountChange($0) }
                    )
                ) {
                    if accountOptions.isEmpty && candidate.accountId.isEmpty {
                        Text("허용된 계정 없음").tag("")
                    }
                    if !candidate.accountId.isEmpty && !accountOptions.contains(where: { $0.id == candidate.accountId }) {
                        Text(candidate.accountId).tag(candidate.accountId)
                    }
                    ForEach(accountOptions) { option in
                        Text(option.label).tag(option.id)
                    }
                }
                .pickerStyle(.menu)
                .disabled(!viewModel.canEditPolicy || (accountOptions.isEmpty && candidate.accountId.isEmpty))
                .accessibilityLabel("\(accessibilityPrefix) 계정")
            }

            pickerRow(title: "모델", palette: palette) {
                Picker(
                    "\(accessibilityPrefix) 모델",
                    selection: Binding(
                        get: { candidate.model ?? "" },
                        set: { onModelChange($0.isEmpty ? nil : $0) }
                    )
                ) {
                    Text("기본 모델").tag("")
                    if let currentModel = candidate.model, !modelOptions.contains(where: { $0.id == currentModel }) {
                        Text(currentModel).tag(currentModel)
                    }
                    ForEach(modelOptions) { option in
                        Text(option.displayLabel).tag(option.id)
                    }
                }
                .pickerStyle(.menu)
                .disabled(!viewModel.canEditPolicy || (modelOptions.isEmpty && candidate.model == nil))
                .accessibilityLabel("\(accessibilityPrefix) 모델")
            }

            pickerRow(title: "추론 강도", palette: palette) {
                Picker(
                    "\(accessibilityPrefix) 추론 강도",
                    selection: Binding(
                        get: { candidate.effort ?? "" },
                        set: { onEffortChange($0.isEmpty ? nil : $0) }
                    )
                ) {
                    Text("기본 강도").tag("")
                    if let currentEffort = candidate.effort, !effortOptions.contains(currentEffort) {
                        Text(currentEffort).tag(currentEffort)
                    }
                    ForEach(effortOptions, id: \.self) { effort in
                        Text(effort).tag(effort)
                    }
                }
                .pickerStyle(.menu)
                .disabled(!viewModel.canEditPolicy || (effortOptions.isEmpty && candidate.effort == nil))
                .accessibilityLabel("\(accessibilityPrefix) 추론 강도")
            }
        }
    }

    @ViewBuilder
    private func pickerRow<Control: View>(
        title: String,
        palette: AgentFlowPalette,
        @ViewBuilder control: () -> Control
    ) -> some View {
        if dynamicTypeSize.isAccessibilitySize {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                control()
                    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
            }
        } else {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(title)
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                Spacer(minLength: 0)
                control()
                    .frame(minHeight: 44)
            }
        }
    }

    private func iconActionButton(
        systemName: String,
        label: String,
        identifier: String,
        enabled: Bool,
        tint: Color,
        action: @escaping () -> Void
    ) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .frame(minWidth: 44, minHeight: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .foregroundStyle(tint)
        .disabled(!enabled)
        .accessibilityLabel(label)
        .accessibilityIdentifier(identifier)
    }
}
