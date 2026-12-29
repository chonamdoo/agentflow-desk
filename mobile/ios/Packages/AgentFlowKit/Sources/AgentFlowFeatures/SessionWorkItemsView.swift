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
    public private(set) var evidenceDraftsByItemId: [String: String] = [:]
    public var errorMessage: String?
    public var conflictNotice: String?

    private struct PendingCreateFingerprint: Equatable {
        let sessionId: String
        let hostId: String
        let authContextKey: String
        let title: String
        let assignee: String?
        let verbatimConstraint: String?
    }

    private var activeSessionId: String?
    private var activeHostId: String?
    private var activeAuthContextKey: String?
    private var hasLoadedActiveScope = false
    private var loadGeneration: UInt64 = 0
    private var historyGeneration: UInt64 = 0
    private var mutationGeneration: UInt64 = 0
    private var needsReloadAfterMutation = false
    private var pendingCreateFingerprint: PendingCreateFingerprint?
    private var pendingCreateIdempotencyKey: String?

    public init() {}

    public func evidenceDraft(for item: SessionWorkItem) -> String {
        evidenceDraftsByItemId[item.id] ?? item.evidenceRef ?? ""
    }

    public func setEvidenceDraft(_ text: String, forItemId itemId: String) {
        evidenceDraftsByItemId[itemId] = text
    }

    public func clearDrafts() {
        evidenceDraftsByItemId = [:]
    }

    public func matchesLoadedScope(sessionId: String, hostId: String?) -> Bool {
        hasLoadedActiveScope && activeSessionId == sessionId && activeHostId == hostId
    }

    public func reset(sessionId: String? = nil, hostId: String? = nil) {
        loadGeneration &+= 1
        historyGeneration &+= 1
        mutationGeneration &+= 1
        activeSessionId = sessionId
        activeHostId = hostId
        activeAuthContextKey = nil
        hasLoadedActiveScope = false
        items = []
        historyEntries = []
        historyFilterItemId = nil
        evidenceDraftsByItemId = [:]
        isLoading = false
        isLoadingHistory = false
        isMutating = false
        isRunDoneTruth = false
        errorMessage = nil
        conflictNotice = nil
        needsReloadAfterMutation = false
        pendingCreateFingerprint = nil
        pendingCreateIdempotencyKey = nil
    }

    private static func mergeMonotonicWorkItems(
        existing: [SessionWorkItem],
        incoming: [SessionWorkItem]
    ) -> [SessionWorkItem] {
        guard !existing.isEmpty else { return incoming }
        let existingById = Dictionary(
            existing.map { ($0.id, $0) },
            uniquingKeysWith: { first, second in
                second.revision >= first.revision ? second : first
            }
        )
        return incoming.map { item in
            if let previous = existingById[item.id], previous.revision > item.revision {
                return previous
            }
            return item
        }
    }

    public func load(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        preserveDrafts: Bool = false,
        repository: (any SessionWorkItemsRepository)?
    ) async {
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        if isMutating, activeSessionId == sessionId, activeHostId == hostId, activeAuthContextKey == resolvedAuthKey {
            needsReloadAfterMutation = true
            return
        }
        loadGeneration &+= 1
        let gen = loadGeneration
        let switchedSessionOrHost = activeSessionId != sessionId || activeHostId != hostId
        let switchedContext = switchedSessionOrHost || activeAuthContextKey != resolvedAuthKey
        activeSessionId = sessionId
        activeHostId = hostId
        activeAuthContextKey = resolvedAuthKey
        if switchedContext {
            historyGeneration &+= 1
            mutationGeneration &+= 1
            isLoadingHistory = false
            needsReloadAfterMutation = false
            conflictNotice = nil
            isMutating = false
            pendingCreateFingerprint = nil
            pendingCreateIdempotencyKey = nil
            if switchedSessionOrHost || !preserveDrafts {
                items = []
                historyEntries = []
                evidenceDraftsByItemId = [:]
                hasLoadedActiveScope = false
            }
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
            items = Self.mergeMonotonicWorkItems(existing: items, incoming: snapshot.workItems)
            hasLoadedActiveScope = true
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
            errorMessage = "읽기 전용 연결 또는 제한 상태에서는 할 일을 추가할 수 없습니다."
            return false
        }
        guard let repository, let hostId, !hostId.isEmpty else {
            errorMessage = "연결된 Nara가 없어 할 일을 저장할 수 없습니다."
            return false
        }
        let trimmedTitle = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedTitle.isEmpty else {
            errorMessage = "할 일 제목을 입력해 주세요."
            return false
        }

        let cleanAssignee = SessionWorkItemsPolicy.normalizedOptionalText(assignee)
        let cleanConstraint = SessionWorkItemsPolicy.normalizedOptionalText(verbatimConstraint)
        let fingerprint = PendingCreateFingerprint(
            sessionId: sessionId,
            hostId: hostId,
            authContextKey: resolvedAuthKey,
            title: trimmedTitle,
            assignee: cleanAssignee,
            verbatimConstraint: cleanConstraint
        )
        let idempotencyKey: String
        if pendingCreateFingerprint == fingerprint, let existingKey = pendingCreateIdempotencyKey {
            idempotencyKey = existingKey
        } else {
            let generated = "ios-create-\(UUID().uuidString.lowercased())"
            pendingCreateFingerprint = fingerprint
            pendingCreateIdempotencyKey = generated
            idempotencyKey = generated
        }

        loadGeneration &+= 1
        isLoading = false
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
                    assignee: cleanAssignee,
                    verbatimConstraint: cleanConstraint,
                    idempotencyKey: idempotencyKey
                )
            )
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            pendingCreateFingerprint = nil
            pendingCreateIdempotencyKey = nil
            loadGeneration &+= 1
            isLoading = false
            items = Self.mergeMonotonicWorkItems(existing: items, incoming: result.workItems)
            hasLoadedActiveScope = true
            isRunDoneTruth = false
            if needsReloadAfterMutation {
                needsReloadAfterMutation = false
                isMutating = false
                await load(sessionId: sessionId, hostId: hostId, authContextKey: resolvedAuthKey, repository: repository)
            }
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
            errorMessage = "읽기 전용 연결 또는 제한 상태에서는 할 일 상태를 바꿀 수 없습니다."
            return false
        }
        if let validationError = SessionWorkItemsPolicy.validateTransition(targetStatus: status, evidenceRef: evidenceRef) {
            errorMessage = validationError
            return false
        }
        guard let repository, let hostId, !hostId.isEmpty else {
            errorMessage = "연결된 Nara가 없어 할 일 상태를 바꿀 수 없습니다."
            return false
        }

        let cleanEvidence = SessionWorkItemsPolicy.normalizedOptionalText(evidenceRef)
        let idempotencyKey = SessionWorkItemsPolicy.transitionIdempotencyKey(
            sessionId: sessionId,
            workItemId: item.id,
            expectedRevision: item.revision,
            status: status,
            evidenceRef: cleanEvidence
        )

        loadGeneration &+= 1
        isLoading = false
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
                    evidenceRef: cleanEvidence,
                    expectedRevision: item.revision,
                    idempotencyKey: idempotencyKey
                )
            )
            guard mutationGeneration == mutGen,
                  activeSessionId == sessionId,
                  activeHostId == hostId,
                  activeAuthContextKey == resolvedAuthKey else {
                return false
            }
            loadGeneration &+= 1
            isLoading = false
            items = Self.mergeMonotonicWorkItems(existing: items, incoming: result.workItems)
            hasLoadedActiveScope = true
            isRunDoneTruth = false
            if needsReloadAfterMutation {
                needsReloadAfterMutation = false
                isMutating = false
                await load(sessionId: sessionId, hostId: hostId, authContextKey: resolvedAuthKey, repository: repository)
            }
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
                isMutating = false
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
        let resolvedAuthKey = authContextKey ?? hostId ?? "offline"
        guard activeSessionId == sessionId,
              activeHostId == hostId,
              activeAuthContextKey == resolvedAuthKey else {
            return .failed
        }
        if ok {
            evidenceDraftsByItemId.removeValue(forKey: item.id)
            return .succeeded
        }
        if let evidenceRef {
            evidenceDraftsByItemId[item.id] = evidenceRef
        }
        if conflictNotice != nil {
            return .dismissedForConflict
        }
        return .failed
    }
}

public enum SessionWorkItemsDestination: Hashable, Identifiable {
    case create
    case verify(SessionWorkItem)
    case history(workItemId: String?)

    public var id: String {
        switch self {
        case .create: return "create"
        case .verify(let item): return "verify-\(item.id)"
        case .history(let workItemId): return "history-\(workItemId ?? "all")"
        }
    }
}

public struct SessionWorkItemsDestinationView: View {
    let destination: SessionWorkItemsDestination
    let viewModel: SessionWorkItemsViewModel
    let sessionId: String
    let hostId: String?
    let authContextKey: String?
    let isExpired: Bool
    let canMutate: Bool
    let repository: (any SessionWorkItemsRepository)?
    let showsCancelButton: Bool
    let onClose: () -> Void

    private var resolvedAuthContextKey: String {
        SessionWorkItemsSectionView.resolveAuthContextKey(
            authContextKey: authContextKey,
            hostId: hostId,
            canMutate: canMutate
        )
    }

    public var body: some View {
        switch destination {
        case .create:
            SessionWorkItemsCreateView(
                viewModel: viewModel,
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: resolvedAuthContextKey,
                isExpired: isExpired,
                canMutate: canMutate,
                repository: repository,
                showsCancelButton: showsCancelButton,
                onClose: onClose
            )
        case .verify(let item):
            SessionWorkItemsVerifyView(
                item: item,
                viewModel: viewModel,
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: resolvedAuthContextKey,
                isExpired: isExpired,
                canMutate: canMutate,
                repository: repository,
                showsCancelButton: showsCancelButton,
                onClose: onClose
            )
        case .history:
            SessionWorkItemsHistoryView(
                viewModel: viewModel,
                isExpired: isExpired,
                showsCancelButton: showsCancelButton,
                onClose: onClose
            )
        }
    }
}

private struct SessionWorkItemsCreateView: View {
    let viewModel: SessionWorkItemsViewModel
    let sessionId: String
    let hostId: String?
    let authContextKey: String
    let isExpired: Bool
    let canMutate: Bool
    let repository: (any SessionWorkItemsRepository)?
    let showsCancelButton: Bool
    let onClose: () -> Void

    @State private var newTitle = ""
    @State private var newAssignee = ""
    @State private var newConstraint = ""

    var body: some View {
        Form {
            if isExpired {
                Section {
                    NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                        .accessibilityIdentifier("session-work-items-create-expired-note")
                }
            }
            if let errorMessage = viewModel.errorMessage {
                Section {
                    RefusalNoticeBanner(title: "할 일 오류", detail: errorMessage) {
                        viewModel.errorMessage = nil
                    }
                }
            }
            Section("새 할 일") {
                TextField("제목", text: $newTitle)
                TextField("담당자 (선택)", text: $newAssignee)
                TextField("보존할 원문 제약 (선택)", text: $newConstraint)
            }
        }
        .navigationTitle("할 일 추가")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            if showsCancelButton {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소", action: onClose)
                }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("저장") {
                    guard SessionWorkItemsSectionView.canSubmitSheetAction(
                        canMutate: canMutate,
                        isExpired: isExpired,
                        isMutating: viewModel.isMutating,
                        hasRequiredText: !newTitle.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ) else { return }
                    let title = newTitle
                    let assignee = SessionWorkItemsPolicy.normalizedOptionalText(newAssignee)
                    let constraint = SessionWorkItemsPolicy.normalizedOptionalText(newConstraint)
                    Task {
                        let ok = await viewModel.createItem(
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: authContextKey,
                            canMutate: canMutate,
                            title: title,
                            assignee: assignee,
                            verbatimConstraint: constraint,
                            repository: repository
                        )
                        if ok { onClose() }
                    }
                }
                .disabled(
                    !SessionWorkItemsSectionView.canSubmitSheetAction(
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

private struct SessionWorkItemsVerifyView: View {
    let item: SessionWorkItem
    let viewModel: SessionWorkItemsViewModel
    let sessionId: String
    let hostId: String?
    let authContextKey: String
    let isExpired: Bool
    let canMutate: Bool
    let repository: (any SessionWorkItemsRepository)?
    let showsCancelButton: Bool
    let onClose: () -> Void

    var body: some View {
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
                TextField(
                    "예: 커밋 번호, 시험 기록 경로",
                    text: Binding(
                        get: { viewModel.evidenceDraft(for: item) },
                        set: { viewModel.setEvidenceDraft($0, forItemId: item.id) }
                    )
                )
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
            if showsCancelButton {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소", action: onClose)
                }
            }
            ToolbarItem(placement: .confirmationAction) {
                Button("완료 기록") {
                    let evidence = viewModel.evidenceDraft(for: item)
                    guard SessionWorkItemsSectionView.canSubmitSheetAction(
                        canMutate: canMutate,
                        isExpired: isExpired,
                        isMutating: viewModel.isMutating,
                        hasRequiredText: !evidence.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
                    ) else { return }
                    Task {
                        let outcome = await viewModel.submitVerification(
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: authContextKey,
                            canMutate: canMutate,
                            item: item,
                            evidenceRef: evidence,
                            repository: repository
                        )
                        switch outcome {
                        case .succeeded, .dismissedForConflict:
                            onClose()
                        case .failed:
                            break
                        }
                    }
                }
                .accessibilityIdentifier("session-work-items-verify-submit-button")
                .disabled(
                    !SessionWorkItemsSectionView.canSubmitSheetAction(
                        canMutate: canMutate,
                        isExpired: isExpired,
                        isMutating: viewModel.isMutating,
                        hasRequiredText: !viewModel.evidenceDraft(for: item)
                            .trimmingCharacters(in: .whitespacesAndNewlines)
                            .isEmpty
                    )
                )
            }
        }
    }
}

private struct SessionWorkItemsHistoryView: View {
    @Environment(\.colorScheme) private var colorScheme
    let viewModel: SessionWorkItemsViewModel
    let isExpired: Bool
    let showsCancelButton: Bool
    let onClose: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        ScrollView {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                if isExpired {
                    NaraNote(message: NaraCopy.connectionExpired, tone: .failed)
                        .accessibilityIdentifier("session-work-items-history-expired-note")
                }
                InlineNotice(
                    tone: .idle,
                    icon: "clock.arrow.circlepath",
                    title: "할 일 변경 이력",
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
        .navigationTitle("할 일 이력")
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            if showsCancelButton {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기", action: onClose)
                }
            }
        }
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
    private let streamNote: String?

    private var resolvedAuthContextKey: String {
        Self.resolveAuthContextKey(authContextKey: authContextKey, hostId: hostId, canMutate: canMutate)
    }

    nonisolated public static func resolveAuthContextKey(
        authContextKey: String?,
        hostId: String?,
        canMutate: Bool
    ) -> String {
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

    private let externalViewModel: SessionWorkItemsViewModel?
    private let onOpenDestination: ((SessionWorkItemsDestination) -> Void)?
    @State private var ownedViewModel = SessionWorkItemsViewModel()
    @State private var isExpanded: Bool
    @State private var showingCreateSheet = false
    @State private var showingHistorySheet = false
    @State private var pendingVerifyItem: SessionWorkItem?

    private var viewModel: SessionWorkItemsViewModel {
        externalViewModel ?? ownedViewModel
    }

    public init(
        sessionId: String,
        hostId: String?,
        authContextKey: String? = nil,
        sheetScopeKey: String? = nil,
        isExpired: Bool = false,
        canMutate: Bool,
        refreshTrigger: UInt64 = 0,
        initiallyExpanded: Bool = false,
        repository: (any SessionWorkItemsRepository)?,
        streamNote: String? = nil,
        viewModel: SessionWorkItemsViewModel? = nil,
        onOpenDestination: ((SessionWorkItemsDestination) -> Void)? = nil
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
        self.streamNote = streamNote
        self.externalViewModel = viewModel
        self.onOpenDestination = onOpenDestination
    }

    internal init(
        sessionId: String,
        hostId: String?,
        canMutate: Bool,
        initialExpanded: Bool,
        initialViewModel: SessionWorkItemsViewModel
    ) {
        self.sessionId = sessionId
        self.hostId = hostId
        self.authContextKey = nil
        self.sheetScopeKey = nil
        self.isExpired = false
        self.canMutate = canMutate
        self.refreshTrigger = 0
        self.repository = nil
        self.streamNote = nil
        self.externalViewModel = nil
        self.onOpenDestination = nil
        _isExpanded = State(initialValue: initialExpanded)
        _ownedViewModel = State(initialValue: initialViewModel)
    }

    private func openCreateDestination() {
        viewModel.errorMessage = nil
        if let onOpenDestination {
            onOpenDestination(.create)
        } else {
            showingCreateSheet = true
        }
    }

    private func openVerifyDestination(for item: SessionWorkItem) {
        viewModel.errorMessage = nil
        if let onOpenDestination {
            onOpenDestination(.verify(item))
        } else {
            pendingVerifyItem = item
        }
    }

    private func openHistoryDestination(workItemId: String?) {
        if let onOpenDestination {
            onOpenDestination(.history(workItemId: workItemId))
        } else {
            showingHistorySheet = true
        }
        Task {
            await viewModel.loadHistory(
                sessionId: sessionId,
                hostId: hostId,
                authContextKey: resolvedAuthContextKey,
                workItemId: workItemId,
                repository: repository
            )
        }
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let content = sectionContent(palette: palette)
        if onOpenDestination != nil {
            content
        } else {
            content
                .sheet(isPresented: $showingCreateSheet) {
                    NavigationStack {
                        SessionWorkItemsDestinationView(
                            destination: .create,
                            viewModel: viewModel,
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: resolvedAuthContextKey,
                            isExpired: isExpired,
                            canMutate: canMutate,
                            repository: repository,
                            showsCancelButton: true,
                            onClose: { showingCreateSheet = false }
                        )
                    }
                }
                .sheet(item: $pendingVerifyItem) { item in
                    NavigationStack {
                        SessionWorkItemsDestinationView(
                            destination: .verify(item),
                            viewModel: viewModel,
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: resolvedAuthContextKey,
                            isExpired: isExpired,
                            canMutate: canMutate,
                            repository: repository,
                            showsCancelButton: true,
                            onClose: { pendingVerifyItem = nil }
                        )
                    }
                }
                .sheet(isPresented: $showingHistorySheet) {
                    NavigationStack {
                        SessionWorkItemsDestinationView(
                            destination: .history(workItemId: nil),
                            viewModel: viewModel,
                            sessionId: sessionId,
                            hostId: hostId,
                            authContextKey: resolvedAuthContextKey,
                            isExpired: isExpired,
                            canMutate: canMutate,
                            repository: repository,
                            showsCancelButton: true,
                            onClose: { showingHistorySheet = false }
                        )
                    }
                }
        }
    }

    private func sectionContent(palette: AgentFlowPalette) -> some View {
        let openCount = viewModel.items.filter { !$0.status.isTerminal }.count

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Button {
                    isExpanded.toggle()
                } label: {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text("할 일")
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
                    openHistoryDestination(workItemId: nil)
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
                if let streamNote {
                    NaraNote(message: streamNote, tone: .neutral)
                        .accessibilityIdentifier("session-todo-stream-unsupported")
                }

                InlineNotice(
                    tone: .idle,
                    icon: "checkmark.shield",
                    title: "완료 판정과 분리된 할 일",
                    detail: SessionWorkItemsPolicy.runDoneBoundaryNoticeKo
                )

                if let conflictNotice = viewModel.conflictNotice {
                    RefusalNoticeBanner(title: "할 일 충돌", detail: conflictNotice) {
                        viewModel.conflictNotice = nil
                    }
                }

                if let errorMessage = viewModel.errorMessage {
                    RefusalNoticeBanner(title: "할 일 오류", detail: errorMessage) {
                        viewModel.errorMessage = nil
                    }
                }

                if viewModel.isLoading && viewModel.items.isEmpty {
                    ProgressView()
                        .frame(maxWidth: .infinity)
                        .padding(.vertical, AgentFlowSpace.u2)
                } else if viewModel.items.isEmpty {
                    Text("등록된 할 일이 없습니다.")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                } else {
                    ForEach(viewModel.items) { item in
                        workItemRow(item, palette: palette)
                    }
                }

                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    Button("할 일 추가") {
                        openCreateDestination()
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
                    Text("읽기 전용 또는 제한 상태에서는 할 일을 보기만 할 수 있습니다.")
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
                preserveDrafts: isExpired,
                repository: repository
            )
        }
        .onChange(of: resolvedSheetScopeKey) { _, _ in
            showingCreateSheet = false
            pendingVerifyItem = nil
            showingHistorySheet = false
            viewModel.clearDrafts()
        }
        .onChange(of: sessionId) { _, _ in
            showingCreateSheet = false
            pendingVerifyItem = nil
            showingHistorySheet = false
            viewModel.clearDrafts()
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
                    openHistoryDestination(workItemId: item.id)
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
                        openVerifyDestination(for: item)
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
            } else if canMutate {
                AgentFlowWrapLayout(spacing: AgentFlowSpace.u2) {
                    actionButton("다시 열기", palette: palette) {
                        Task {
                            await viewModel.transitionItem(
                                sessionId: sessionId,
                                hostId: hostId,
                                authContextKey: resolvedAuthContextKey,
                                canMutate: canMutate,
                                item: item,
                                to: .open,
                                evidenceRef: nil,
                                repository: repository
                            )
                        }
                    }
                    .disabled(viewModel.isMutating)
                    .accessibilityIdentifier("session-work-items-reopen-\(item.id)")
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
