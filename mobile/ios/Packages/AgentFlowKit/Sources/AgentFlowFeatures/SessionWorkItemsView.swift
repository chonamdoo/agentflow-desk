import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Observation
import SwiftUI

public enum SessionWorkItemVerifySubmitOutcome: Equatable, Sendable {
    case succeeded
    case dismissedForConflict
    case failed
}

@MainActor
@Observable
public final class SessionWorkItemsViewModel {
    public private(set) var items: [SessionWorkItem] = []
    public private(set) var historyEntries: [SessionWorkItemHistoryEntry] = []
    public private(set) var historyFilterItemId: String?
    public private(set) var isLoading: Bool = false
    public private(set) var isLoadingHistory: Bool = false
    public private(set) var isMutating: Bool = false
    public private(set) var isRunDoneTruth: Bool = false
    public var errorMessage: String?
    public var conflictNotice: String?

    private var activeSessionId: String?
    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var loadGeneration: UInt64 = 0
    private var historyGeneration: UInt64 = 0
    private var mutationGeneration: UInt64 = 0

    public init() {}

    public func load(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        repository: (any SessionWorkItemsRepository)?
    ) async {
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        loadGeneration &+= 1
        let gen = loadGeneration
        let switchedContext = activeSessionId != sessionId
            || activeHostId != hostId
            || activeAuthContextKey != resolvedAuthKey
        activeSessionId = sessionId
        activeHostId = hostId
        activeAuthContextKey = resolvedAuthKey
        if switchedContext {
            historyGeneration &+= 1
            mutationGeneration &+= 1
            items = []
            historyEntries = []
            conflictNotice = nil
            isMutating = false
        }
        errorMessage = nil

        guard let repository, let hostId, !hostId.isEmpty else {
            isLoading = false
            return
        }

        isLoading = true
        defer {
            if loadGeneration == gen {
                isLoading = false
            }
        }
        do {
            let snapshot = try await repository.fetchWorkItems(sessionId: sessionId)
            guard loadGeneration == gen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return
            }
            items = snapshot.workItems
            isRunDoneTruth = false
        } catch {
            guard loadGeneration == gen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return
            }
            errorMessage = SessionWorkItemsPolicy.userFacingError(error)
        }
    }

    public func loadHistory(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        workItemId: String?,
        repository: (any SessionWorkItemsRepository)?
    ) async {
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        historyGeneration &+= 1
        let gen = historyGeneration
        historyFilterItemId = workItemId
        guard let repository, let hostId, !hostId.isEmpty else {
            historyEntries = []
            return
        }
        isLoadingHistory = true
        defer {
            if historyGeneration == gen {
                isLoadingHistory = false
            }
        }
        do {
            let snapshot = try await repository.fetchHistory(sessionId: sessionId, workItemId: workItemId)
            guard historyGeneration == gen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return
            }
            historyEntries = snapshot.history
            isRunDoneTruth = false
        } catch {
            guard historyGeneration == gen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return
            }
            errorMessage = SessionWorkItemsPolicy.userFacingError(error)
        }
    }

    @discardableResult
    public func createItem(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        canMutate: Bool,
        title: String,
        assignee: String?,
        verbatimConstraint: String?,
        repository: (any SessionWorkItemsRepository)?
    ) async -> Bool {
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        guard !isMutating else { return false }
        guard canMutate else {
            errorMessage = "읽기 전용 연결 또는 제한 상태에서는 작업 항목을 추가할 수 없습니다."
            return false
        }
        guard let repository, let hostId, !hostId.isEmpty else {
            errorMessage = "연결된 Nara가 없어 작업 항목을 저장할 수 없습니다."
            return false
        }
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty else {
            errorMessage = "작업 항목 제목을 입력해 주세요."
            return false
        }

        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        errorMessage = nil
        conflictNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }

        do {
            let result = try await repository.createWorkItem(
                sessionId: sessionId,
                input: SessionWorkItemCreateInput(
                    title: trimmedTitle,
                    assignee: assignee?.trimmingCharacters(in: .whitespacesAndNewlines),
                    verbatimConstraint: verbatimConstraint?.trimmingCharacters(in: .whitespacesAndNewlines)
                )
            )
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            items = result.workItems
            isRunDoneTruth = false
            return true
        } catch {
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            errorMessage = SessionWorkItemsPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    public func transitionItem(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        canMutate: Bool,
        item: SessionWorkItem,
        to status: SessionWorkItemStatus,
        evidenceRef: String?,
        repository: (any SessionWorkItemsRepository)?
    ) async -> Bool {
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        guard !isMutating else { return false }
        guard canMutate else {
            errorMessage = "읽기 전용 연결 또는 제한 상태에서는 작업 항목 상태를 바꿀 수 없습니다."
            return false
        }
        if let validationError = SessionWorkItemsPolicy.validateTransition(targetStatus: status, evidenceRef: evidenceRef) {
            errorMessage = validationError
            return false
        }
        guard let repository, let hostId, !hostId.isEmpty else {
            errorMessage = "연결된 Nara가 없어 작업 항목 상태를 바꿀 수 없습니다."
            return false
        }

        mutationGeneration &+= 1
        let mutGen = mutationGeneration
        isMutating = true
        errorMessage = nil
        conflictNotice = nil
        defer {
            if mutationGeneration == mutGen {
                isMutating = false
            }
        }

        do {
            let result = try await repository.transitionWorkItem(
                sessionId: sessionId,
                workItemId: item.id,
                input: SessionWorkItemTransitionInput(
                    status: status,
                    evidenceRef: evidenceRef,
                    expectedRevision: item.revision
                )
            )
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            items = result.workItems
            isRunDoneTruth = false
            return true
        } catch {
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            if SessionWorkItemsPolicy.isStaleRevisionConflict(error) {
                conflictNotice = SessionWorkItemsPolicy.userFacingError(error)
                await load(sessionId: sessionId, hostId: hostId, authContextKey: resolvedAuthKey, repository: repository)
            } else {
                errorMessage = SessionWorkItemsPolicy.userFacingError(error)
            }
            return false
        }
    }

    public func submitVerification(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        canMutate: Bool,
        item: SessionWorkItem,
        evidenceRef: String?,
        repository: (any SessionWorkItemsRepository)?
    ) async -> SessionWorkItemVerifySubmitOutcome {
        let ok = await transitionItem(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: authContextKey,
            canMutate: canMutate,
            item: item,
            to: .verifiedDone,
            evidenceRef: evidenceRef,
            repository: repository
        )
        if ok {
            return .succeeded
        }
        if conflictNotice != nil {
            return .dismissedForConflict
        }
        return .failed
    }
}

public struct SessionWorkItemsSectionView: View {
    @Environment(\.colorScheme) private var colorScheme
    private let sessionId: String
    private let hostId: String?
    private let authContextKey: String?
    private let sheetScopeKey: String?
    private let isExpired: Bool
    private let canMutate: Bool
    private let refreshTrigger: UInt64
    private let repository: (any SessionWorkItemsRepository)?

    private var resolvedAuthContextKey: String {
        authContextKey ?? "\(hostId ?? "offline"):\(canMutate ? "rw" : "ro")"
    }

    private var resolvedSheetScopeKey: String {
        sheetScopeKey ?? Self.defaultSheetScopeKey(sessionId: sessionId, hostId: hostId)
    }

    nonisolated public static func defaultSheetScopeKey(sessionId: String, hostId: String?) -> String {
        "\(sessionId)|\(hostId ?? "offline")"
    }

    nonisolated public static func canSubmitSheetAction(
        canMutate: Bool,
        isExpired: Bool,
        isMutating: Bool,
        hasRequiredText: Bool
    ) -> Bool {
        canMutate && !isExpired && !isMutating && hasRequiredText
    }

    @State private var viewModel = SessionWorkItemsViewModel()
    @State private var isExpanded: Bool
    @State private var showingCreateSheet = false
    @State private var showingHistorySheet = false
    @State private var pendingVerifyItem: SessionWorkItem?
    @State private var newTitle = ""
    @State private var newAssignee = ""
    @State private var newConstraint = ""
    @State private var evidenceInput = ""

    public init(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        sheetScopeKey: String? = nil,
        isExpired: Bool = false,
        canMutate: Bool,
        refreshTrigger: UInt64 = 0,
        initiallyExpanded: Bool = false,
        repository: (any SessionWorkItemsRepository)?
    ) {
        self.sessionId = sessionId
        self.hostId = hostId
        self.authContextKey = authContextKey
        self.sheetScopeKey = sheetScopeKey
        self.isExpired = isExpired
        self.canMutate = canMutate
        self.refreshTrigger = refreshTrigger
        self._isExpanded = State(initialValue: initiallyExpanded)
        self.repository = repository
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let openCount = viewModel.items.filter { !$0.status.isTerminal }.count

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Button {
                    isExpanded.toggle()
                } label: {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("세션 작업 체크리스트")
                            .font(AgentFlowFont.ui.weight(.semibold))
                            .foregroundStyle(palette.fg)
                        StatusPill(
                            text: "\(openCount)/\(viewModel.items.count)",
                            tone: openCount > 0 ? .running : .idle
                        )
                        Spacer(minLength: 0)
                        Image(systemName: isExpanded ? "chevron.up" : "chevron.down")
                            .font(AgentFlowFont.xxxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                    }
                    .frame(minHeight: 44)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("session-work-items-toggle")

                Button {
                    showingHistorySheet = true
                    Task {
                        await viewModel.loadHistory(
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: resolvedAuthContextKey,
                            workItemId: nil,
                            repository: repository
                        )
                    }
                } label: {
                    Text("이력")
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.accent)
                        .frame(minWidth: 44, minHeight: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("session-work-items-history-button")
            }

            if isExpanded {
                InlineNotice(
                    tone: .idle,
                    icon: "checkmark.shield",
                    title: "완료 판정과 분리된 세션 체크리스트",
                    detail: SessionWorkItemsPolicy.runDoneBoundaryNoticeKo
                )

                if let conflictNotice = viewModel.conflictNotice {
                    RefusalNoticeBanner(title: "구버전 충돌", detail: conflictNotice) {
                        viewModel.conflictNotice = nil
                    }
                }

                if let errorMessage = viewModel.errorMessage {
                    RefusalNoticeBanner(title: "작업 항목 오류", detail: errorMessage) {
                        viewModel.errorMessage = nil
                    }
                }

                if viewModel.isLoading && viewModel.items.isEmpty {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u2)
                } else if viewModel.items.isEmpty {
                    Text("등록된 세션 작업 항목이 없습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else {
                    ForEach(viewModel.items) { item in
                        workItemRow(item, palette: palette)
                    }
                }

                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    Button("항목 추가") {
                        newTitle = ""
                        newAssignee = ""
                        newConstraint = ""
                        viewModel.errorMessage = nil
                        showingCreateSheet = true
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(!canMutate || viewModel.isMutating)
                    .accessibilityIdentifier("session-work-items-add")
                    Button("새로고침") {
                        Task {
                            await viewModel.load(
                                sessionId: sessionId,
                                hostId: hostId,
                                authContextKey: resolvedAuthContextKey,
                                repository: repository
                            )
                        }
                    }
                    .buttonStyle(SurfaceSecondaryButtonStyle())
                    .disabled(viewModel.isLoading)
                    .accessibilityIdentifier("session-work-items-refresh-button")
                }
                if !canMutate {
                    Text("읽기 전용 또는 제한 상태에서는 체크리스트를 조회만 할 수 있습니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .task(id: "\(sessionId)-\(resolvedAuthContextKey)-\(refreshTrigger)") {
            await viewModel.load(
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: resolvedAuthContextKey,
                repository: repository
            )
        }
        .onChange(of: resolvedSheetScopeKey) { _, _ in
            showingCreateSheet = false
            pendingVerifyItem = nil
            showingHistorySheet = false
        }
        .sheet(isPresented: $showingCreateSheet) {
            NavigationStack {
                Form {
                    if isExpired {
                        Section {
                            NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                                .accessibilityIdentifier("session-work-items-create-expired-note")
                        }
                    }
                    if let errorMessage = viewModel.errorMessage {
                        Section {
                            RefusalNoticeBanner(title: "작업 항목 오류", detail: errorMessage) {
                                viewModel.errorMessage = nil
                            }
                        }
                    }
                    Section("새 작업 항목") {
                        TextField("제목", text: $newTitle)
                        TextField("담당자 (선택)", text: $newAssignee)
                        TextField("보존할 원문 제약 (선택)", text: $newConstraint)
                    }
                }
                .navigationTitle("체크리스트 추가")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("취소") { showingCreateSheet = false }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("저장") {
                            guard Self.canSubmitSheetAction(
                                canMutate: canMutate,
                                isExpired: isExpired,
                                isMutating: viewModel.isMutating,
                                hasRequiredText: !newTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            ) else { return }
                            let title = newTitle
                            let assignee = newAssignee.isEmpty ? nil : newAssignee
                            let constraint = newConstraint.isEmpty ? nil : newConstraint
                            Task {
                                let ok = await viewModel.createItem(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: resolvedAuthContextKey,
                                    canMutate: canMutate,
                                    title: title,
                                    assignee: assignee,
                                    verbatimConstraint: constraint,
                                    repository: repository
                                )
                                if ok { showingCreateSheet = false }
                            }
                        }
                        .disabled(
                            !Self.canSubmitSheetAction(
                                canMutate: canMutate,
                                isExpired: isExpired,
                                isMutating: viewModel.isMutating,
                                hasRequiredText: !newTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            )
                        )
                    }
                }
            }
        }
        .sheet(item: $pendingVerifyItem) { item in
            NavigationStack {
                Form {
                    if isExpired {
                        Section {
                            NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                                .accessibilityIdentifier("session-work-items-verify-expired-note")
                        }
                    }
                    if let errorMessage = viewModel.errorMessage {
                        Section {
                            RefusalNoticeBanner(title: "검증 완료 오류", detail: errorMessage) {
                                viewModel.errorMessage = nil
                            }
                        }
                    }
                    Section("종결 증거 입력 (필수)") {
                        Text(item.title).font(AgentFlowFont.ui.weight(.semibold))
                        TextField("예: commit SHA, test log path", text: $evidenceInput)
                            .accessibilityIdentifier("session-work-items-verify-evidence-input")
                        Text(SessionWorkItemsPolicy.runDoneBoundaryNoticeKo)
                            .font(AgentFlowFont.xxxs)
                    }
                }
                .navigationTitle("검증 완료 처리")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("취소") { pendingVerifyItem = nil }
                    }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("완료 기록") {
                            guard Self.canSubmitSheetAction(
                                canMutate: canMutate,
                                isExpired: isExpired,
                                isMutating: viewModel.isMutating,
                                hasRequiredText: !evidenceInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            ) else { return }
                            let evidence = evidenceInput
                            Task {
                                let outcome = await viewModel.submitVerification(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: resolvedAuthContextKey,
                                    canMutate: canMutate,
                                    item: item,
                                    evidenceRef: evidence,
                                    repository: repository
                                )
                                switch outcome {
                                case .succeeded:
                                    evidenceInput = ""
                                    pendingVerifyItem = nil
                                case .dismissedForConflict:
                                    pendingVerifyItem = nil
                                case .failed:
                                    break
                                }
                            }
                        }
                        .accessibilityIdentifier("session-work-items-verify-submit-button")
                        .disabled(
                            !Self.canSubmitSheetAction(
                                canMutate: canMutate,
                                isExpired: isExpired,
                                isMutating: viewModel.isMutating,
                                hasRequiredText: !evidenceInput.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                            )
                        )
                    }
                }
            }
        }
        .sheet(isPresented: $showingHistorySheet) {
            NavigationStack {
                ScrollView {
                    VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                        if isExpired {
                            NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                                .accessibilityIdentifier("session-work-items-history-expired-note")
                        }
                        InlineNotice(
                            tone: .idle,
                            icon: "clock.arrow.circlepath",
                            title: "작업 항목 변경 이력",
                            detail: SessionWorkItemsPolicy.runDoneBoundaryNoticeKo
                        )
                        if viewModel.isLoadingHistory {
                            ProgressView().frame(maxWidth: .infinity)
                        } else if viewModel.historyEntries.isEmpty {
                            Text("기록된 변경 이력이 없습니다.")
                                .font(AgentFlowFont.xxs)
                                .foregroundStyle(palette.fg3)
                        } else {
                            ForEach(viewModel.historyEntries) { entry in
                                VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                                    HStack(spacing: AgentFlowSpace.u2) {
                                        StatusPill(text: entry.toStatus.labelKo, tone: entry.toStatus.tone)
                                        Text("r\(entry.revision) · \(entry.action)")
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg3)
                                        Spacer(minLength: 0)
                                        Text(UserFacingCopy.actorLabelKo(entry.actor))
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.fg4)
                                    }
                                    Text(entry.title)
                                        .font(AgentFlowFont.ui.weight(.semibold))
                                        .foregroundStyle(palette.fg)
                                        .fixedSize(horizontal: false, vertical: true)
                                    if let evidence = entry.evidenceRef, !evidence.isEmpty {
                                        Text("증거: \(evidence)")
                                            .font(AgentFlowFont.monoXxs)
                                            .foregroundStyle(palette.done)
                                    }
                                    Text(entry.createdAt)
                                        .font(AgentFlowFont.monoXxs)
                                        .foregroundStyle(palette.fg4)
                                }
                                .padding(AgentFlowSpace.u3)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .agentFlowCard()
                            }
                        }
                    }
                    .padding(AgentFlowSpace.u4)
                }
                .screenBackground(palette)
                .navigationTitle("체크리스트 이력")
                #if os(iOS)
                .navigationBarTitleDisplayMode(.inline)
                #endif
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) {
                        Button("닫기") { showingHistorySheet = false }
                    }
                }
            }
        }
    }

    private func workItemRow(_ item: SessionWorkItem, palette: AgentFlowPalette) -> some View {
        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
            HStack(spacing: AgentFlowSpace.u2) {
                StatusPill(text: item.status.labelKo, tone: item.status.tone)
                Text("r\(item.revision)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.fg4)
                if let assignee = item.assignee, !assignee.isEmpty {
                    KindTag(assignee)
                }
                Spacer(minLength: 0)
                Button("이력") {
                    showingHistorySheet = true
                    Task {
                        await viewModel.loadHistory(
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: resolvedAuthContextKey,
                            workItemId: item.id,
                            repository: repository
                        )
                    }
                }
                .font(AgentFlowFont.xxxs.weight(.semibold))
                .foregroundStyle(palette.accent)
                .frame(minWidth: 44, minHeight: 44)
            }
            if item.pinned || item.humanProtected || item.lastEditor != nil {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u1_5) {
                    if item.pinned {
                        KindTag("고정")
                            .accessibilityIdentifier("session-work-item-pinned-\(item.id)")
                    }
                    if item.humanProtected {
                        KindTag("보호됨")
                            .accessibilityIdentifier("session-work-item-protected-\(item.id)")
                    }
                    if let editor = item.lastEditor {
                        KindTag(editor.labelKo)
                            .accessibilityIdentifier("session-work-item-editor-\(item.id)")
                    }
                }
            }
            Text(item.title)
                .font(AgentFlowFont.ui.weight(.semibold))
                .foregroundStyle(palette.fg)
                .fixedSize(horizontal: false, vertical: true)
            if let constraint = item.verbatimConstraint, !constraint.isEmpty {
                Text("제약: \(constraint)")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let evidence = item.evidenceRef, !evidence.isEmpty {
                Text("종결 증거: \(evidence)")
                    .font(AgentFlowFont.monoXxs)
                    .foregroundStyle(palette.done)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !item.status.isTerminal {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    if item.status != .inProgress {
                        actionButton("진행 중", palette: palette) {
                            Task {
                                await viewModel.transitionItem(
                                    sessionId: sessionId,
                                    hostId: hostId,
                                    authContextKey: resolvedAuthContextKey,
                                    canMutate: canMutate,
                                    item: item,
                                    to: .inProgress,
                                    evidenceRef: nil,
                                    repository: repository
                                )
                            }
                        }
                        .disabled(!canMutate || viewModel.isMutating)
                    }
                    actionButton("검증 완료", palette: palette) {
                        viewModel.errorMessage = nil
                        evidenceInput = item.evidenceRef ?? ""
                        pendingVerifyItem = item
                    }
                    .disabled(!canMutate || viewModel.isMutating)
                    .accessibilityIdentifier("session-work-items-verify-\(item.id)")
                    actionButton("제외", palette: palette) {
                        Task {
                            await viewModel.transitionItem(
                                sessionId: sessionId,
                                hostId: hostId,
                                authContextKey: resolvedAuthContextKey,
                                canMutate: canMutate,
                                item: item,
                                to: .droppedByUser,
                                evidenceRef: nil,
                                repository: repository
                            )
                        }
                    }
                    .disabled(!canMutate || viewModel.isMutating)
                }
            }
        }
        .padding(AgentFlowSpace.u2_5)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                .fill(palette.s2)
        )
    }

    private func actionButton(_ label: String, palette: AgentFlowPalette, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(label)
                .font(AgentFlowFont.xxs.weight(.semibold))
                .foregroundStyle(palette.fg)
                .padding(.horizontal, AgentFlowSpace.u3)
                .frame(minHeight: 44)
                .background(
                    RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                        .fill(palette.s1)
                )
        }
        .buttonStyle(TactileCardButtonStyle())
        .disabled(viewModel.isMutating)
    }
}
