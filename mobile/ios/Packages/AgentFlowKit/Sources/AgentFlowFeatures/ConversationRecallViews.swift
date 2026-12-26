import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Foundation
import Observation
import SwiftUI

@MainActor
@Observable
public final class OwnerRecallSearchViewModel {
    public private(set) var capabilities: ConversationRecallCapabilities?
    public private(set) var capabilitiesError: ConversationRecallBlockReason?
    public private(set) var hits: [OwnerTranscriptSearchHit] = []
    public private(set) var nextCursor: String?
    public private(set) var isLoadingSearch: Bool = false
    public private(set) var searchBlockReason: ConversationRecallBlockReason?
    public var inspectingHit: OwnerTranscriptSearchHit?
    public private(set) var inspectedSource: OwnerItemSource?
    public private(set) var isLoadingSource: Bool = false
    public private(set) var sourceError: ConversationRecallBlockReason?
    public var pendingApprovalSource: OwnerItemSource?
    public var approvalPinned: Bool = false
    public private(set) var isApproving: Bool = false
    public private(set) var approvalSuccessNotice: String?
    public private(set) var approvalError: ConversationRecallBlockReason?
    public private(set) var canEditWorkspace: Bool
    public private(set) var activeHostId: String?

    private var capabilitiesSeq: UInt64 = 0
    private var searchSeq: UInt64 = 0
    private var sourceSeq: UInt64 = 0
    private var approvalSeq: UInt64 = 0

    public init(hostId: String? = nil, canEditWorkspace: Bool = true) {
        self.activeHostId = hostId
        self.canEditWorkspace = canEditWorkspace
    }

    public func syncConnection(canEditWorkspace: Bool) {
        self.canEditWorkspace = canEditWorkspace
    }

    public func resetForConnectionChange(hostId: String?, canEditWorkspace: Bool) {
        capabilitiesSeq &+= 1
        searchSeq &+= 1
        sourceSeq &+= 1
        approvalSeq &+= 1
        self.activeHostId = hostId
        self.canEditWorkspace = canEditWorkspace
        capabilities = nil
        capabilitiesError = nil
        hits = []
        nextCursor = nil
        isLoadingSearch = false
        searchBlockReason = nil
        inspectingHit = nil
        inspectedSource = nil
        isLoadingSource = false
        sourceError = nil
        pendingApprovalSource = nil
        approvalPinned = false
        isApproving = false
        approvalSuccessNotice = nil
        approvalError = nil
    }

    public func clearResults() {
        searchSeq &+= 1
        hits = []
        nextCursor = nil
        isLoadingSearch = false
        searchBlockReason = nil
    }

    public func loadCapabilities(
        client: (any ConversationRecallClientProtocol)?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        capabilitiesSeq &+= 1
        let seq = capabilitiesSeq
        guard isConnected, !requiresRepair, scope != nil, let client else {
            capabilities = nil
            capabilitiesError = requiresRepair ? .unauthorized : .offline
            return
        }
        capabilitiesError = nil
        do {
            let loaded = try await client.loadCapabilities()
            guard seq == capabilitiesSeq else { return }
            capabilities = loaded
            capabilitiesError = nil
        } catch {
            guard seq == capabilitiesSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized {
                onUnauthorized?()
            }
            if reason == .oldServer {
                capabilities = .oldServer
                capabilitiesError = nil
            } else {
                capabilities = nil
                capabilitiesError = reason
            }
        }
    }

    public func search(
        query: String,
        projectId: String?,
        includeArchived: Bool = true,
        cursor: String? = nil,
        client: (any ConversationRecallClientProtocol)?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        let trimmed = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else {
            clearResults()
            return
        }
        searchSeq &+= 1
        let seq = searchSeq
        if cursor == nil {
            hits = []
            nextCursor = nil
        }
        searchBlockReason = nil

        if capabilities == nil && isConnected && !requiresRepair && scope != nil, let client {
            await loadCapabilities(
                client: client,
                isConnected: isConnected,
                requiresRepair: requiresRepair,
                scope: scope,
                onUnauthorized: onUnauthorized
            )
            guard seq == searchSeq else { return }
            if capabilities == nil, let capabilitiesError {
                isLoadingSearch = false
                searchBlockReason = capabilitiesError
                return
            }
        }

        let gate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            forWrite: false
        )
        if let reason = gate.blockReason {
            isLoadingSearch = false
            searchBlockReason = reason
            return
        }
        guard let client else {
            isLoadingSearch = false
            searchBlockReason = .offline
            return
        }

        isLoadingSearch = true
        defer {
            if seq == searchSeq {
                isLoadingSearch = false
            }
        }
        do {
            let response = try await client.searchOwnerTranscripts(
                query: trimmed,
                projectId: projectId,
                sessionId: nil,
                role: nil,
                includeArchived: includeArchived,
                limit: ConversationRecallContract.defaultSearchLimit,
                cursor: cursor
            )
            guard seq == searchSeq else { return }
            var seen = Set(hits.map(\.id))
            let newHits = response.hits.filter { seen.insert($0.id).inserted }
            hits.append(contentsOf: newHits)
            nextCursor = response.nextCursor == cursor ? nil : response.nextCursor
            searchBlockReason = nil
        } catch {
            guard seq == searchSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized {
                onUnauthorized?()
            }
            searchBlockReason = reason
        }
    }

    public func inspectSource(
        hit: OwnerTranscriptSearchHit,
        client: (any ConversationRecallClientProtocol)?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        sourceSeq &+= 1
        let seq = sourceSeq
        inspectingHit = hit
        inspectedSource = nil
        sourceError = nil
        approvalSuccessNotice = nil
        approvalError = nil

        let gate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            forWrite: false
        )
        if let reason = gate.blockReason {
            isLoadingSource = false
            sourceError = reason
            return
        }
        guard let client else {
            isLoadingSource = false
            sourceError = .offline
            return
        }

        isLoadingSource = true
        defer {
            if seq == sourceSeq {
                isLoadingSource = false
            }
        }
        do {
            let source = try await client.fetchItemSource(sessionId: hit.sessionId, itemId: hit.itemId)
            guard seq == sourceSeq else { return }
            inspectedSource = source
            sourceError = nil
        } catch {
            guard seq == sourceSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized {
                onUnauthorized?()
            }
            sourceError = reason
        }
    }

    public func dismissSourceSheet() {
        sourceSeq &+= 1
        approvalSeq &+= 1
        inspectingHit = nil
        inspectedSource = nil
        isLoadingSource = false
        sourceError = nil
        pendingApprovalSource = nil
        approvalPinned = false
        isApproving = false
        approvalSuccessNotice = nil
        approvalError = nil
    }

    public func beginApproval(for source: OwnerItemSource) {
        pendingApprovalSource = source
        approvalPinned = false
        approvalError = nil
        approvalSuccessNotice = nil
    }

    public func cancelApproval() {
        pendingApprovalSource = nil
        approvalPinned = false
        approvalError = nil
    }

    public func confirmApproval(
        client: (any ConversationRecallClientProtocol)?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> ApproveRecallMemoryResponse? {
        guard let source = pendingApprovalSource, !isApproving else { return nil }
        approvalSeq &+= 1
        let seq = approvalSeq
        approvalError = nil
        approvalSuccessNotice = nil

        let gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope
        )
        if let reason = gate.blockReason {
            approvalError = reason
            return nil
        }
        guard let client else {
            approvalError = .offline
            return nil
        }

        isApproving = true
        defer {
            if seq == approvalSeq {
                isApproving = false
            }
        }
        do {
            let request = ApproveRecallMemoryRequest(
                source: source,
                pinned: approvalPinned
            )
            let response = try await client.approveMemory(request)
            guard seq == approvalSeq else { return nil }
            pendingApprovalSource = nil
            approvalPinned = false
            approvalError = nil
            approvalSuccessNotice = response.duplicate
                ? "이미 승인한 문장입니다."
                : "다음 대화에서도 사용하도록 승인했습니다."
            return response
        } catch {
            guard seq == approvalSeq else { return nil }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized {
                onUnauthorized?()
            }
            approvalError = reason
            return nil
        }
    }
}

@MainActor
@Observable
public final class NewSessionRecallController {
    public private(set) var capabilities: ConversationRecallCapabilities?
    public private(set) var attachedQuotes: [AttachedQuoteDraft] = []
    public private(set) var quoteVerificationError: ConversationRecallBlockReason?
    public private(set) var isVerifyingQuotes: Bool = false
    public private(set) var memoriesResponse: RecallMemoryListResponse?
    public private(set) var isLoadingMemories: Bool = false
    public private(set) var memoriesError: ConversationRecallBlockReason?
    public private(set) var excludedMemoryIds: Set<String> = []
    public private(set) var verifiedSourceByMemoryId: [String: OwnerItemSource] = [:]
    public private(set) var sourceErrorByMemoryId: [String: ConversationRecallBlockReason] = [:]
    public private(set) var activeHostId: String?
    public private(set) var activeProjectId: String?

    private var loadSeq: UInt64 = 0
    private var verifySeq: UInt64 = 0
    private var sourceSeq: UInt64 = 0

    public init() {}

    public var plannedMemoryIds: [String] {
        memoriesResponse?.nextSession?.memoryIds ?? []
    }

    public var activePlannedMemories: [RecallMemory] {
        guard let response = memoriesResponse else { return [] }
        let byId = Dictionary(response.items.map { ($0.memoryId, $0) }, uniquingKeysWith: { first, _ in first })
        return plannedMemoryIds.compactMap { byId[$0] }
    }

    public var sendableExcludeIds: [String] {
        guard capabilities?.isApprovedRecallAvailable == true else { return [] }
        return ConversationRecallPolicy.sendableExcludeMemoryIds(
            excluded: excludedMemoryIds,
            plannedIds: plannedMemoryIds
        )
    }

    public func resetForConnectionChange(hostId: String?, projectId: String?) {
        loadSeq &+= 1
        verifySeq &+= 1
        sourceSeq &+= 1
        activeHostId = hostId
        activeProjectId = projectId
        capabilities = nil
        attachedQuotes = []
        quoteVerificationError = nil
        isVerifyingQuotes = false
        memoriesResponse = nil
        isLoadingMemories = false
        memoriesError = nil
        excludedMemoryIds = []
        verifiedSourceByMemoryId = [:]
        sourceErrorByMemoryId = [:]
    }

    @discardableResult
    public func attachQuote(_ draft: AttachedQuoteDraft) -> Bool {
        if let activeHostId, !activeHostId.isEmpty, draft.hostId != activeHostId {
            quoteVerificationError = .hostContextChanged
            return false
        }
        quoteVerificationError = nil
        if let existing = attachedQuotes.firstIndex(where: { $0.id == draft.id }) {
            attachedQuotes[existing] = draft
            return true
        }
        if attachedQuotes.count >= ConversationRecallContract.maxQuoteRefs {
            quoteVerificationError = .recallBudgetExceeded
            return false
        }
        attachedQuotes.append(draft)
        return true
    }

    public func removeQuote(sessionId: String, itemId: String) {
        attachedQuotes.removeAll { $0.ref.sessionId == sessionId && $0.ref.itemId == itemId }
        if attachedQuotes.isEmpty {
            quoteVerificationError = nil
        }
    }

    public func clearQuotesAfterSend() {
        attachedQuotes = []
        quoteVerificationError = nil
    }

    public func clearError() {
        quoteVerificationError = nil
    }

    public func toggleExcludeMemory(_ memoryId: String) {
        if excludedMemoryIds.contains(memoryId) {
            excludedMemoryIds.remove(memoryId)
        } else {
            excludedMemoryIds.insert(memoryId)
        }
    }

    public func loadForNewSession(
        projectId: String,
        hostId: String?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        loadSeq &+= 1
        let seq = loadSeq
        activeHostId = hostId
        activeProjectId = projectId
        memoriesError = nil

        guard isConnected, !requiresRepair, let scope, let client else {
            capabilities = nil
            memoriesResponse = nil
            isLoadingMemories = false
            memoriesError = requiresRepair ? .unauthorized : .offline
            return
        }

        isLoadingMemories = true
        defer {
            if seq == loadSeq {
                isLoadingMemories = false
            }
        }
        do {
            let loadedCapabilities = try await client.loadCapabilities()
            guard seq == loadSeq else { return }
            capabilities = loadedCapabilities

            let memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
                capabilities: loadedCapabilities,
                isConnected: isConnected,
                requiresRepair: requiresRepair,
                scope: scope
            )
            if let reason = memoryGate.blockReason {
                memoriesResponse = nil
                memoriesError = reason
                excludedMemoryIds = []
                return
            }

            let list = try await client.listMemories(projectId: projectId, excludeMemoryIds: [])
            guard seq == loadSeq else { return }
            memoriesResponse = list
            memoriesError = nil
            let validIds = Set(list.nextSession?.memoryIds ?? [])
            excludedMemoryIds = excludedMemoryIds.intersection(validIds)
        } catch {
            guard seq == loadSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized {
                onUnauthorized?()
            }
            memoriesResponse = nil
            memoriesError = reason
        }
    }

    public func verifySource(
        for memory: RecallMemory,
        client: (any ConversationRecallClientProtocol)?
    ) async {
        guard let client else {
            sourceErrorByMemoryId[memory.memoryId] = .offline
            return
        }
        sourceSeq &+= 1
        let seq = sourceSeq
        do {
            let source = try await client.fetchItemSource(
                sessionId: memory.sourceSessionId,
                itemId: memory.sourceItemId
            )
            guard seq == sourceSeq else { return }
            if source.matchesRevision(of: memory) {
                verifiedSourceByMemoryId[memory.memoryId] = source
                sourceErrorByMemoryId.removeValue(forKey: memory.memoryId)
            } else {
                verifiedSourceByMemoryId.removeValue(forKey: memory.memoryId)
                sourceErrorByMemoryId[memory.memoryId] = .revisionChanged
            }
        } catch {
            guard seq == sourceSeq else { return }
            verifiedSourceByMemoryId.removeValue(forKey: memory.memoryId)
            sourceErrorByMemoryId[memory.memoryId] = ConversationRecallPolicy.classifyError(error)
        }
    }

    public func verifyBeforeSend(
        projectId: String,
        hostId: String?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Result<(quoteRefs: [QuoteRef], excludeMemoryIds: [String]), ConversationRecallBlockReason> {
        let wantsQuotes = !attachedQuotes.isEmpty
        let wantsExcludes = !excludedMemoryIds.isEmpty
        guard wantsQuotes || wantsExcludes else {
            return .success((quoteRefs: [], excludeMemoryIds: []))
        }

        verifySeq &+= 1
        let seq = verifySeq
        isVerifyingQuotes = true
        quoteVerificationError = nil
        defer {
            if seq == verifySeq {
                isVerifyingQuotes = false
            }
        }

        if requiresRepair {
            quoteVerificationError = .unauthorized
            return .failure(.unauthorized)
        }
        guard isConnected, let scope, let hostId, !hostId.isEmpty, let client else {
            quoteVerificationError = .offline
            return .failure(.offline)
        }
        if scope != .standard {
            quoteVerificationError = .readonly
            return .failure(.readonly)
        }

        let liveCapabilities: ConversationRecallCapabilities
        do {
            liveCapabilities = try await client.loadCapabilities()
            guard seq == verifySeq else { return .failure(.hostContextChanged) }
            capabilities = liveCapabilities
        } catch {
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            quoteVerificationError = reason
            return .failure(reason)
        }

        var verifiedExcludes: [String] = []
        if wantsExcludes {
            let memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
                capabilities: liveCapabilities,
                isConnected: isConnected,
                requiresRepair: requiresRepair,
                scope: scope
            )
            if let reason = memoryGate.blockReason {
                quoteVerificationError = reason
                return .failure(reason)
            }
            if isLoadingMemories {
                quoteVerificationError = .checking
                return .failure(.checking)
            }
            if let memoriesError {
                quoteVerificationError = memoriesError
                return .failure(memoriesError)
            }
            do {
                verifiedExcludes = try ConversationRecallPolicy.validatedSendableExcludeMemoryIds(
                    excluded: excludedMemoryIds,
                    plannedIds: plannedMemoryIds
                )
            } catch {
                let reason = ConversationRecallPolicy.classifyError(error)
                quoteVerificationError = reason
                return .failure(reason)
            }
        }

        var verifiedQuoteRefs: [QuoteRef] = []
        if wantsQuotes {
            let quoteGate = ConversationRecallPolicy.evaluateQuoteGate(
                capabilities: liveCapabilities,
                isConnected: isConnected,
                requiresRepair: requiresRepair,
                scope: scope,
                forWrite: true
            )
            if let reason = quoteGate.blockReason {
                quoteVerificationError = reason
                return .failure(reason)
            }
            if attachedQuotes.count > ConversationRecallContract.maxQuoteRefs {
                quoteVerificationError = .recallBudgetExceeded
                return .failure(.recallBudgetExceeded)
            }
            let verification = await Self.fetchAndVerifyQuoteSources(
                quotes: attachedQuotes,
                targetProjectId: projectId,
                requireMatchingProject: true,
                hostId: hostId,
                client: client,
                isCurrent: { seq == self.verifySeq },
                onUnauthorized: onUnauthorized
            )
            guard seq == verifySeq else { return .failure(.hostContextChanged) }
            switch verification {
            case .success(let refs):
                verifiedQuoteRefs = refs
            case .failure(let reason):
                quoteVerificationError = reason
                return .failure(reason)
            }
        }

        return .success((
            quoteRefs: ConversationRecallPolicy.canonicalizeQuoteRefs(verifiedQuoteRefs),
            excludeMemoryIds: verifiedExcludes
        ))
    }

    public static func verifySessionQuotesBeforeSend(
        quotes: [AttachedQuoteDraft],
        targetProjectId: String?,
        hostId: String?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> Result<[QuoteRef], ConversationRecallBlockReason> {
        guard !quotes.isEmpty else { return .success([]) }
        if requiresRepair { return .failure(.unauthorized) }
        guard isConnected, let scope, let hostId, !hostId.isEmpty, let client else {
            return .failure(.offline)
        }
        if scope != .standard { return .failure(.readonly) }
        if quotes.count > ConversationRecallContract.maxQuoteRefs {
            return .failure(.recallBudgetExceeded)
        }

        let liveCapabilities: ConversationRecallCapabilities
        do {
            liveCapabilities = try await client.loadCapabilities()
        } catch {
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            return .failure(reason)
        }

        let gate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: liveCapabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            forWrite: true
        )
        if let reason = gate.blockReason {
            return .failure(reason)
        }

        return await fetchAndVerifyQuoteSources(
            quotes: quotes,
            targetProjectId: targetProjectId,
            requireMatchingProject: false,
            hostId: hostId,
            client: client,
            onUnauthorized: onUnauthorized
        )
    }

    private enum QuoteVerificationFailure: Error, Sendable {
        case blocked(ConversationRecallBlockReason)
    }

    private static func fetchAndVerifyQuoteSources(
        quotes: [AttachedQuoteDraft],
        targetProjectId: String?,
        requireMatchingProject: Bool,
        hostId: String,
        client: any ConversationRecallClientProtocol,
        isCurrent: @MainActor () -> Bool = { true },
        onUnauthorized: (@MainActor () -> Void)?
    ) async -> Result<[QuoteRef], ConversationRecallBlockReason> {
        for draft in quotes where draft.hostId != hostId {
            return .failure(.hostContextChanged)
        }
        let normalizedTarget = targetProjectId.flatMap { $0.isEmpty ? nil : $0 }
        do {
            let verified = try await withThrowingTaskGroup(of: (Int, QuoteRef).self) { group in
                for (index, draft) in quotes.enumerated() {
                    group.addTask {
                        let source: OwnerItemSource
                        do {
                            source = try await client.fetchItemSource(
                                sessionId: draft.ref.sessionId,
                                itemId: draft.ref.itemId
                            )
                        } catch {
                            if Task.isCancelled || error is CancellationError {
                                throw CancellationError()
                            }
                            throw QuoteVerificationFailure.blocked(ConversationRecallPolicy.classifyError(error))
                        }
                        if !source.matchesRevision(of: draft.ref) {
                            throw QuoteVerificationFailure.blocked(.revisionChanged)
                        }
                        if source.isSharedRoom {
                            throw QuoteVerificationFailure.blocked(.crossScopeRecallForbidden)
                        }
                        if requireMatchingProject {
                            if source.projectId != targetProjectId {
                                throw QuoteVerificationFailure.blocked(.crossScopeRecallForbidden)
                            }
                        } else if let normalizedTarget, source.projectId != normalizedTarget {
                            throw QuoteVerificationFailure.blocked(.crossScopeRecallForbidden)
                        }
                        return (index, source.quoteRef)
                    }
                }
                var collected: [(Int, QuoteRef)] = []
                collected.reserveCapacity(quotes.count)
                for try await pair in group {
                    guard isCurrent() else {
                        group.cancelAll()
                        throw QuoteVerificationFailure.blocked(.hostContextChanged)
                    }
                    collected.append(pair)
                }
                return collected.sorted { $0.0 < $1.0 }.map(\.1)
            }
            guard isCurrent() else { return .failure(.hostContextChanged) }
            return .success(ConversationRecallPolicy.canonicalizeQuoteRefs(verified))
        } catch QuoteVerificationFailure.blocked(let reason) {
            guard isCurrent() else { return .failure(.hostContextChanged) }
            if reason == .unauthorized { onUnauthorized?() }
            return .failure(reason)
        } catch {
            guard isCurrent() else { return .failure(.hostContextChanged) }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            return .failure(reason)
        }
    }
}

@MainActor
@Observable
public final class ApprovedMemoriesViewModel {
    public private(set) var capabilities: ConversationRecallCapabilities?
    public var selectedProjectId: String?
    public private(set) var memories: [RecallMemory] = []
    public private(set) var nextSessionPlan: RecallNextSessionPlan?
    public private(set) var auditEntries: [RecallAuditEntry] = []
    public private(set) var isLoadingMemories: Bool = false
    public private(set) var isLoadingAudit: Bool = false
    public private(set) var memoriesError: ConversationRecallBlockReason?
    public private(set) var auditError: ConversationRecallBlockReason?
    public var pendingRevokeMemory: RecallMemory?
    public private(set) var isRevoking: Bool = false
    public private(set) var revokeNotice: String?
    public private(set) var revokeError: ConversationRecallBlockReason?
    public private(set) var verifiedSourceByMemoryId: [String: OwnerItemSource] = [:]
    public private(set) var sourceErrorByMemoryId: [String: ConversationRecallBlockReason] = [:]
    public private(set) var loadingSourceMemoryIds: Set<String> = []
    public private(set) var canEditWorkspace: Bool

    private var loadSeq: UInt64 = 0
    private var auditSeq: UInt64 = 0
    private var revokeSeq: UInt64 = 0
    private var sourceSeqByMemoryId: [String: UInt64] = [:]

    public init(canEditWorkspace: Bool = true) {
        self.canEditWorkspace = canEditWorkspace
    }

    public func syncConnection(canEditWorkspace: Bool) {
        self.canEditWorkspace = canEditWorkspace
    }

    public func resetForConnectionChange(canEditWorkspace: Bool) {
        loadSeq &+= 1
        auditSeq &+= 1
        revokeSeq &+= 1
        sourceSeqByMemoryId = [:]
        self.canEditWorkspace = canEditWorkspace
        capabilities = nil
        selectedProjectId = nil
        memories = []
        nextSessionPlan = nil
        auditEntries = []
        isLoadingMemories = false
        isLoadingAudit = false
        memoriesError = nil
        auditError = nil
        pendingRevokeMemory = nil
        isRevoking = false
        revokeNotice = nil
        revokeError = nil
        verifiedSourceByMemoryId = [:]
        sourceErrorByMemoryId = [:]
        loadingSourceMemoryIds = []
    }

    public func loadInitial(
        projectId: String?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        selectedProjectId = projectId
        await refreshAll(
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            client: client,
            onUnauthorized: onUnauthorized
        )
    }

    public func selectProject(
        _ projectId: String?,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        selectedProjectId = projectId
        revokeNotice = nil
        revokeError = nil
        await loadMemories(
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            client: client,
            onUnauthorized: onUnauthorized
        )
    }

    public func refreshAll(
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        loadSeq &+= 1
        let seq = loadSeq
        memoriesError = nil
        auditError = nil

        guard isConnected, !requiresRepair, let scope, let client else {
            capabilities = nil
            memories = []
            nextSessionPlan = nil
            auditEntries = []
            memoriesError = requiresRepair ? .unauthorized : .offline
            auditError = requiresRepair ? .unauthorized : .offline
            return
        }

        isLoadingMemories = true
        do {
            let loadedCapabilities = try await client.loadCapabilities()
            guard seq == loadSeq else { return }
            capabilities = loadedCapabilities
        } catch {
            guard seq == loadSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            isLoadingMemories = false
            memoriesError = reason
            auditError = reason
            return
        }

        await loadMemories(
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            client: client,
            onUnauthorized: onUnauthorized
        )
        await loadAudit(
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            client: client,
            onUnauthorized: onUnauthorized
        )
    }

    public func loadMemories(
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        loadSeq &+= 1
        let seq = loadSeq
        memoriesError = nil

        let gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope
        )
        if let reason = gate.blockReason {
            isLoadingMemories = false
            memories = []
            nextSessionPlan = nil
            memoriesError = reason
            return
        }
        guard let client else {
            isLoadingMemories = false
            memoriesError = .offline
            return
        }

        isLoadingMemories = true
        defer {
            if seq == loadSeq {
                isLoadingMemories = false
            }
        }
        do {
            let list = try await client.listMemories(projectId: selectedProjectId, excludeMemoryIds: [])
            guard seq == loadSeq else { return }
            memories = list.items
            nextSessionPlan = list.nextSession
            memoriesError = nil
        } catch {
            guard seq == loadSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            memories = []
            nextSessionPlan = nil
            memoriesError = reason
        }
    }

    public func loadAudit(
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        auditSeq &+= 1
        let seq = auditSeq
        auditError = nil

        let quoteGate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            forWrite: false
        )
        if let reason = quoteGate.blockReason {
            isLoadingAudit = false
            auditEntries = []
            auditError = reason
            return
        }
        guard let client else {
            isLoadingAudit = false
            auditError = .offline
            return
        }

        isLoadingAudit = true
        defer {
            if seq == auditSeq {
                isLoadingAudit = false
            }
        }
        do {
            let response = try await client.listAudit(limit: ConversationRecallContract.defaultAuditLimit)
            guard seq == auditSeq else { return }
            auditEntries = response.items
            auditError = nil
        } catch {
            guard seq == auditSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            auditEntries = []
            auditError = reason
        }
    }

    public func loadSource(
        for memory: RecallMemory,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async {
        guard let client else {
            sourceErrorByMemoryId[memory.memoryId] = .offline
            return
        }
        let nextSeq = (sourceSeqByMemoryId[memory.memoryId] ?? 0) &+ 1
        sourceSeqByMemoryId[memory.memoryId] = nextSeq
        loadingSourceMemoryIds.insert(memory.memoryId)
        defer {
            if sourceSeqByMemoryId[memory.memoryId] == nextSeq {
                loadingSourceMemoryIds.remove(memory.memoryId)
            }
        }
        do {
            let source = try await client.fetchItemSource(
                sessionId: memory.sourceSessionId,
                itemId: memory.sourceItemId
            )
            guard sourceSeqByMemoryId[memory.memoryId] == nextSeq else { return }
            if source.matchesRevision(of: memory) {
                verifiedSourceByMemoryId[memory.memoryId] = source
                sourceErrorByMemoryId.removeValue(forKey: memory.memoryId)
            } else {
                verifiedSourceByMemoryId.removeValue(forKey: memory.memoryId)
                sourceErrorByMemoryId[memory.memoryId] = .revisionChanged
            }
        } catch {
            guard sourceSeqByMemoryId[memory.memoryId] == nextSeq else { return }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            verifiedSourceByMemoryId.removeValue(forKey: memory.memoryId)
            sourceErrorByMemoryId[memory.memoryId] = reason
        }
    }

    public func requestRevoke(_ memory: RecallMemory) {
        pendingRevokeMemory = memory
        revokeError = nil
        revokeNotice = nil
    }

    public func cancelRevoke() {
        pendingRevokeMemory = nil
        revokeError = nil
    }

    public func confirmRevoke(
        _ memory: RecallMemory? = nil,
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: (any ConversationRecallClientProtocol)?,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) async -> RevokeRecallMemoryResponse? {
        guard let targetMemory = memory ?? pendingRevokeMemory, !isRevoking else { return nil }
        revokeSeq &+= 1
        let seq = revokeSeq
        pendingRevokeMemory = nil
        revokeError = nil
        revokeNotice = nil

        let gate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities: capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope
        )
        if let reason = gate.blockReason {
            revokeError = reason
            return nil
        }
        guard let client else {
            revokeError = .offline
            return nil
        }

        isRevoking = true
        defer {
            if seq == revokeSeq {
                isRevoking = false
            }
        }
        do {
            let response = try await client.revokeMemory(memoryId: targetMemory.memoryId)
            guard seq == revokeSeq else { return nil }
            pendingRevokeMemory = nil
            if let index = memories.firstIndex(where: { $0.memoryId == response.memory.memoryId }) {
                memories[index] = response.memory
            }
            if let plan = nextSessionPlan {
                let remaining = plan.memoryIds.filter { $0 != response.memory.memoryId }
                nextSessionPlan = RecallNextSessionPlan(
                    memoryIds: remaining,
                    skipped: plan.skipped,
                    totalBytes: plan.totalBytes
                )
            }
            revokeNotice = response.alreadyRevoked
                ? "이미 철회된 기억입니다. 이미 보낸 요청에서는 회수되지 않습니다."
                : "철회했습니다. 원래 대화는 남고 이후 새 대화에는 들어가지 않습니다."
            await loadAudit(
                isConnected: isConnected,
                requiresRepair: requiresRepair,
                scope: scope,
                client: client,
                onUnauthorized: onUnauthorized
            )
            return response
        } catch {
            guard seq == revokeSeq else { return nil }
            let reason = ConversationRecallPolicy.classifyError(error)
            if reason == .unauthorized { onUnauthorized?() }
            revokeError = reason
            return nil
        }
    }
}

struct AttachedQuotesBannerView: View {
    @Environment(\.colorScheme) private var colorScheme
    let quotes: [AttachedQuoteDraft]
    let refusal: ConversationRecallBlockReason?
    let isVerifying: Bool
    let onRemoveQuote: (String, String) -> Void
    let onDismissRefusal: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let shape = RoundedRectangle(cornerRadius: AgentFlowRadius.lg, style: .continuous)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            if let refusal {
                RefusalNoticeBanner(
                    title: "인용을 보낼 수 없습니다",
                    detail: refusal.userFacingMessageKo,
                    onDismiss: onDismissRefusal
                )
                .accessibilityIdentifier("recall-quote-refusal-banner")
            }

            if !quotes.isEmpty {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Label("이번만 인용 (\(quotes.count)/\(ConversationRecallContract.maxQuoteRefs))", systemImage: "text.quote")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.accent)
                        Spacer(minLength: 0)
                        if isVerifying {
                            ProgressView()
                                .controlSize(.small)
                        }
                    }

                    Text("이 요청에만 참고 자료로 들어가고 기억으로 저장되지 않습니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)

                    ForEach(quotes) { quote in
                        HStack(alignment: .top, spacing: AgentFlowSpace.u2) {
                            VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                                Text("\(quote.authorLabelKo) · 판 \(quote.ref.contentRevision) · \(quote.visibilityLabelKo)")
                                    .font(AgentFlowFont.xxxs.weight(.medium))
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                                Text(quote.previewText)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg)
                                    .lineLimit(3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)

                            Button {
                                onRemoveQuote(quote.ref.sessionId, quote.ref.itemId)
                            } label: {
                                Image(systemName: "xmark")
                                    .font(AgentFlowFont.xxxs.weight(.bold))
                                    .foregroundStyle(palette.fg3)
                                    .frame(minWidth: 44, minHeight: 44)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .disabled(isVerifying)
                            .accessibilityLabel("인용 빼기")
                            .accessibilityIdentifier("recall-quote-remove-\(quote.ref.itemId)")
                        }
                        .padding(AgentFlowSpace.u2)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                                .fill(palette.s2)
                        )
                    }
                }
                .padding(AgentFlowSpace.u3)
                .background(shape.fill(palette.s1))
                .overlay(
                    shape.strokeBorder(
                        refusal == nil ? palette.line : palette.failed.opacity(0.45),
                        lineWidth: AgentFlowBorder.hairline
                    )
                )
                .accessibilityIdentifier("recall-attached-quotes-banner")
            }
        }
    }
}

struct NewSessionApprovedMemoriesCard: View {
    @Environment(\.colorScheme) private var colorScheme
    let controller: NewSessionRecallController
    let client: (any ConversationRecallClientProtocol)?
    let onManageMemories: (() -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let memories = controller.activePlannedMemories
        let skipped = controller.memoriesResponse?.nextSession?.skipped ?? []

        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                Text("이번 새 대화에 들어갈 기억")
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg3)
                    .accessibilityAddTraits(.isHeader)
                Spacer(minLength: 0)
                if let onManageMemories {
                    Button("기억 관리", action: onManageMemories)
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.accent)
                        .frame(minHeight: 44)
                        .accessibilityIdentifier("new-session-manage-memories")
                }
            }

            if controller.isLoadingMemories {
                HStack(spacing: AgentFlowSpace.u2) {
                    ProgressView()
                    Text("승인한 기억을 확인하는 중…")
                        .font(AgentFlowFont.xxs)
                        .foregroundStyle(palette.fg3)
                }
                .padding(AgentFlowSpace.u3)
                .frame(maxWidth: .infinity, alignment: .leading)
                .agentFlowCard()
                .accessibilityIdentifier("new-session-memories-loading")
            } else if let error = controller.memoriesError {
                InlineNotice(
                    tone: error == .featureDisabled || error == .oldServer ? .idle : .needs,
                    icon: "info.circle",
                    title: "승인 기억을 사용할 수 없습니다",
                    detail: error.userFacingMessageKo
                )
                .accessibilityIdentifier("new-session-memories-unavailable")
            } else if memories.isEmpty && skipped.isEmpty {
                Text("들어갈 기억이 없습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
                    .accessibilityIdentifier("new-session-memories-empty")
            } else {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("승인한 기억이 새 대화 첫 요청에 한 번 참고 자료로 들어갑니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)

                    ForEach(memories) { memory in
                        let isExcluded = controller.excludedMemoryIds.contains(memory.memoryId)
                        let verifiedSource = controller.verifiedSourceByMemoryId[memory.memoryId]
                        let sourceError = controller.sourceErrorByMemoryId[memory.memoryId]
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1_5) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                StatusPill(
                                    text: isExcluded ? "이번에는 뺌" : memory.status.labelKo,
                                    tone: isExcluded ? .idle : .done
                                )
                                if memory.pinned {
                                    KindTag("고정")
                                }
                                Text("판 \(memory.contentRevision)")
                                    .font(AgentFlowFont.monoXxs)
                                    .foregroundStyle(palette.fg3)
                                Spacer(minLength: 0)
                            }
                            Text("승인 \(UserFacingCopy.formatIsoDateTimeKo(memory.approvedAt)) · \(memory.visibilityLabelKo)")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                            if let verifiedSource {
                                Text(verifiedSource.text)
                                    .font(AgentFlowFont.xxs)
                                    .foregroundStyle(palette.fg)
                                    .lineLimit(4)
                                    .fixedSize(horizontal: false, vertical: true)
                            } else if let sourceError {
                                Text(sourceError.userFacingMessageKo)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.failed)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                            HStack(spacing: AgentFlowSpace.u2) {
                                Button {
                                    controller.toggleExcludeMemory(memory.memoryId)
                                } label: {
                                    Text(isExcluded ? "다시 넣기" : "이번에는 빼기")
                                        .font(AgentFlowFont.xxs.weight(.semibold))
                                        .foregroundStyle(isExcluded ? palette.accent : palette.fg2)
                                        .padding(.horizontal, AgentFlowSpace.u3)
                                        .frame(minHeight: 44)
                                        .background(
                                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                                .fill(palette.s2)
                                        )
                                }
                                .buttonStyle(.plain)
                                .accessibilityIdentifier("new-session-memory-toggle-\(memory.memoryId)")

                                if verifiedSource == nil {
                                    Button {
                                        Task {
                                            await controller.verifySource(for: memory, client: client)
                                        }
                                    } label: {
                                        Text("원문 확인")
                                            .font(AgentFlowFont.xxs.weight(.semibold))
                                            .foregroundStyle(palette.fg2)
                                            .padding(.horizontal, AgentFlowSpace.u3)
                                            .frame(minHeight: 44)
                                            .background(
                                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                                    .fill(palette.s2)
                                            )
                                    }
                                    .buttonStyle(.plain)
                                    .accessibilityIdentifier("new-session-memory-source-\(memory.memoryId)")
                                }
                            }
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }

                    if !skipped.isEmpty {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                            Text("제외된 기억 (\(skipped.count))")
                                .font(AgentFlowFont.xxxs.weight(.semibold))
                                .foregroundStyle(palette.fg3)
                            ForEach(skipped) { item in
                                Text("\(item.memoryId) · \(item.reasonLabelKo)")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(AgentFlowSpace.u2_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }
                .accessibilityIdentifier("new-session-memories-list")
            }
        }
    }
}

struct OwnerSourceDetailSheet: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.colorScheme) private var colorScheme
    let viewModel: OwnerRecallSearchViewModel
    let hit: OwnerTranscriptSearchHit
    let projectName: String?
    let sessionTitle: String?
    let canQuoteOnce: Bool
    let isConnected: Bool
    let requiresRepair: Bool
    let scope: MobileScope?
    let client: (any ConversationRecallClientProtocol)?
    let onQuoteOnce: ((OwnerItemSource) -> Void)?
    let onApprovedMemory: ((RecallMemory) -> Void)?
    let onUnauthorized: (@MainActor () -> Void)?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let quoteWriteGate = ConversationRecallPolicy.evaluateQuoteGate(
            capabilities: viewModel.capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope,
            forWrite: true
        )
        let memoryGate = ConversationRecallPolicy.evaluateApprovedRecallGate(
            capabilities: viewModel.capabilities,
            isConnected: isConnected,
            requiresRepair: requiresRepair,
            scope: scope
        )

        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    KeyValueCard(rows: [
                        ("작성자", hit.authorLabelKo),
                        ("시각", hit.createdAt),
                        ("프로젝트", projectName ?? hit.projectId ?? "알 수 없음"),
                        ("대화", sessionTitle ?? hit.sessionId),
                        ("공개 범위", hit.visibilityLabelKo)
                    ])

                    if viewModel.isLoadingSource {
                        HStack(spacing: AgentFlowSpace.u2) {
                            ProgressView()
                            Text("원문을 서버에서 다시 읽는 중…")
                                .font(AgentFlowFont.ui)
                                .foregroundStyle(palette.fg2)
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                        .accessibilityIdentifier("recall-source-loading")
                    } else if let sourceError = viewModel.sourceError {
                        RefusalNoticeBanner(
                            title: "원문을 확인하지 못했습니다",
                            detail: sourceError.userFacingMessageKo
                        )
                        .accessibilityIdentifier("recall-source-error")
                    } else if let source = viewModel.inspectedSource {
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text("서버 확인 원문")
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg3)
                                Spacer(minLength: 0)
                                KindTag("판 \(source.contentRevision)")
                                KindTag(String(source.contentSha256.prefix(8)))
                            }
                            Text(source.text)
                                .font(AgentFlowFont.body)
                                .foregroundStyle(palette.fg)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                                .accessibilityIdentifier("recall-source-full-text")
                        }
                        .padding(AgentFlowSpace.u3)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()

                        if let success = viewModel.approvalSuccessNotice {
                            InlineNotice(
                                tone: .done,
                                icon: "checkmark.circle",
                                title: "승인 완료",
                                detail: success
                            )
                            .accessibilityIdentifier("recall-approval-success")
                        }

                        if let approvalError = viewModel.approvalError {
                            RefusalNoticeBanner(
                                title: "승인하지 못했습니다",
                                detail: approvalError.userFacingMessageKo
                            )
                            .accessibilityIdentifier("recall-approval-error")
                        }

                        VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                            if canQuoteOnce, let onQuoteOnce {
                                Button {
                                    onQuoteOnce(source)
                                    dismiss()
                                } label: {
                                    Text("이번만 인용")
                                        .frame(maxWidth: .infinity, minHeight: 44)
                                }
                                .buttonStyle(AchromaticPrimaryButtonStyle())
                                .disabled(!quoteWriteGate.isAllowed)
                                .accessibilityIdentifier("recall-source-quote-once")

                                Text("이번 요청에만 참고 자료로 들어가고 기억으로 저장되지 않습니다.")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)

                                if let reason = quoteWriteGate.blockReason {
                                    Text(reason.userFacingMessageKo)
                                        .font(AgentFlowFont.xxxs)
                                        .foregroundStyle(palette.failed)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }

                            Divider()

                            Button {
                                viewModel.beginApproval(for: source)
                            } label: {
                                Text("다음 대화에서도 사용")
                                    .frame(maxWidth: .infinity, minHeight: 44)
                            }
                            .buttonStyle(SurfaceSecondaryButtonStyle())
                            .disabled(!memoryGate.isAllowed || source.isSharedRoom || viewModel.isApproving)
                            .accessibilityIdentifier("recall-source-approve-memory")

                            if source.isSharedRoom {
                                Text(ConversationRecallBlockReason.crossScopeRecallForbidden.userFacingMessageKo)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.failed)
                                    .fixedSize(horizontal: false, vertical: true)
                            } else if let reason = memoryGate.blockReason {
                                Text(reason.userFacingMessageKo)
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            } else {
                                Text("확인을 거쳐 승인한 경우에만 다음 새 대화 첫 요청에 한 번 참고 자료로 들어갑니다.")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg3)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                    }
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle("원문 확인")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("닫기") { dismiss() }
                }
            }
            .sheet(item: Binding(
                get: { viewModel.pendingApprovalSource },
                set: { if $0 == nil { viewModel.cancelApproval() } }
            )) { pendingSource in
                ApproveMemoryConfirmSheet(
                    source: pendingSource,
                    projectName: projectName,
                    pinned: Binding(
                        get: { viewModel.approvalPinned },
                        set: { viewModel.approvalPinned = $0 }
                    ),
                    isApproving: viewModel.isApproving,
                    error: viewModel.approvalError,
                    onCancel: { viewModel.cancelApproval() },
                    onConfirm: {
                        Task {
                            if let approved = await viewModel.confirmApproval(
                                client: client,
                                isConnected: isConnected,
                                requiresRepair: requiresRepair,
                                scope: scope,
                                onUnauthorized: onUnauthorized
                            ) {
                                onApprovedMemory?(approved.memory)
                            }
                        }
                    }
                )
            }
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
        .presentationCornerRadius(AgentFlowRadius.xl2)
    }
}

private struct ApproveMemoryConfirmSheet: View {
    @Environment(\.colorScheme) private var colorScheme
    let source: OwnerItemSource
    let projectName: String?
    @Binding var pinned: Bool
    let isApproving: Bool
    let error: ConversationRecallBlockReason?
    let onCancel: () -> Void
    let onConfirm: () -> Void

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
                    Text("이 문장을 다음 새 대화에서도 사용할까요?")
                        .font(AgentFlowFont.h2)
                        .foregroundStyle(palette.fg)
                        .fixedSize(horizontal: false, vertical: true)

                    Text("이 프로젝트에서 새로 시작하는 대화의 첫 요청에 한 번 참고 자료로 들어갑니다. 설정 → 승인한 기억에서 언제든 철회할 수 있습니다.")
                        .font(AgentFlowFont.ui)
                        .foregroundStyle(palette.fg2)
                        .fixedSize(horizontal: false, vertical: true)

                    KeyValueCard(rows: [
                        ("프로젝트", projectName ?? source.projectId ?? "알 수 없음"),
                        ("사용 범위", "새 대화 첫 요청 (개인 대화)"),
                        ("원문 판", "판 \(source.contentRevision)")
                    ])

                    VStack(alignment: .leading, spacing: AgentFlowSpace.u1) {
                        Text("승인할 정확한 원문")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.fg3)
                        Text(source.text)
                            .font(AgentFlowFont.body)
                            .foregroundStyle(palette.fg)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()

                    Toggle("우선 적용(고정)", isOn: $pinned)
                        .disabled(isApproving)
                        .accessibilityIdentifier("recall-approve-pinned-toggle")

                    if let error {
                        RefusalNoticeBanner(
                            title: "승인하지 못했습니다",
                            detail: error.userFacingMessageKo
                        )
                    }

                    Button {
                        onConfirm()
                    } label: {
                        HStack(spacing: AgentFlowSpace.u2) {
                            if isApproving { ProgressView() }
                            Text("승인")
                        }
                        .frame(maxWidth: .infinity, minHeight: 44)
                    }
                    .buttonStyle(AchromaticPrimaryButtonStyle())
                    .disabled(isApproving)
                    .accessibilityIdentifier("recall-approve-confirm-button")
                }
                .padding(AgentFlowSpace.u4)
            }
            .screenBackground(palette)
            .navigationTitle("지속 기억 승인")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("취소", action: onCancel)
                        .disabled(isApproving)
                }
            }
            .interactiveDismissDisabled(isApproving)
        }
        .presentationDetents([.medium, .large])
        .presentationDragIndicator(.visible)
    }
}

struct SettingsApprovedMemoriesGate: View {
    let connection: ConnectionStore
    let projects: ProjectsStore?
    let clientOverride: (any ConversationRecallClientProtocol)?

    @Environment(\.scenePhase) private var scenePhase
    @State private var viewModel: ApprovedMemoriesViewModel

    init(
        connection: ConnectionStore,
        projects: ProjectsStore? = nil,
        clientOverride: (any ConversationRecallClientProtocol)? = nil
    ) {
        self.connection = connection
        self.projects = projects
        self.clientOverride = clientOverride
        self._viewModel = State(
            initialValue: ApprovedMemoriesViewModel(canEditWorkspace: connection.state.canEditWorkspace)
        )
    }

    private var connectionIdentity: String {
        let profile = connection.state.activeProfile
        return "\(profile?.id ?? "none")|\(profile?.environmentId ?? "none")|\(connection.state.pairingAttemptId)|\(connection.state.requiresRepair ? "1" : "0")"
    }

    private var isConnected: Bool {
        connection.state.activeProfile != nil && !connection.state.requiresRepair
    }

    var body: some View {
        let resolvedClient: (any ConversationRecallClientProtocol)? = clientOverride
            ?? connection.state.workspace?.conversationRecallClient()
        let availableProjects = projects?.state.projects ?? []
        let initialProjectId = viewModel.selectedProjectId ?? availableProjects.first?.id

        Group {
            if let resolvedClient {
                ApprovedMemoriesSettingsView(
                    viewModel: viewModel,
                    projects: availableProjects,
                    isConnected: isConnected,
                    requiresRepair: connection.state.requiresRepair,
                    scope: connection.state.activeProfile?.scope,
                    client: resolvedClient,
                    onUnauthorized: { connection.send(.sessionUnauthorized) }
                )
                .task(id: connectionIdentity) {
                    viewModel.resetForConnectionChange(canEditWorkspace: connection.state.canEditWorkspace)
                    await viewModel.loadInitial(
                        projectId: availableProjects.first?.id,
                        isConnected: isConnected,
                        requiresRepair: connection.state.requiresRepair,
                        scope: connection.state.activeProfile?.scope,
                        client: resolvedClient,
                        onUnauthorized: { connection.send(.sessionUnauthorized) }
                    )
                }
                .onChange(of: connection.state.canEditWorkspace) { _, editable in
                    viewModel.syncConnection(canEditWorkspace: editable)
                }
                .onChange(of: scenePhase) { oldPhase, newPhase in
                    guard newPhase == .active, oldPhase != .active else { return }
                    Task {
                        await viewModel.loadInitial(
                            projectId: initialProjectId,
                            isConnected: isConnected,
                            requiresRepair: connection.state.requiresRepair,
                            scope: connection.state.activeProfile?.scope,
                            client: resolvedClient,
                            onUnauthorized: { connection.send(.sessionUnauthorized) }
                        )
                    }
                }
            } else {
                EmptyStateCard(
                    title: "연결된 Nara가 없습니다",
                    detail: "기기를 Nara에 연결하면 승인한 기억을 확인하고 철회할 수 있습니다."
                )
            }
        }
    }
}

public struct ApprovedMemoriesSettingsView: View {
    @Environment(\.colorScheme) private var colorScheme
    let viewModel: ApprovedMemoriesViewModel
    let projects: [ProjectSummary]
    let isConnected: Bool
    let requiresRepair: Bool
    let scope: MobileScope?
    let client: any ConversationRecallClientProtocol
    let onUnauthorized: (@MainActor () -> Void)?

    public init(
        viewModel: ApprovedMemoriesViewModel,
        projects: [ProjectSummary],
        isConnected: Bool,
        requiresRepair: Bool,
        scope: MobileScope?,
        client: any ConversationRecallClientProtocol,
        onUnauthorized: (@MainActor () -> Void)? = nil
    ) {
        self.viewModel = viewModel
        self.projects = projects
        self.isConnected = isConnected
        self.requiresRepair = requiresRepair
        self.scope = scope
        self.client = client
        self.onUnauthorized = onUnauthorized
    }

    public var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)

        VStack(alignment: .leading, spacing: AgentFlowSpace.u4) {
            Text("다음 대화에서도 사용하도록 승인한 문장입니다. 철회하면 원래 대화는 남고 이후 새 대화에는 들어가지 않습니다.")
                .font(AgentFlowFont.ui)
                .foregroundStyle(palette.fg2)
                .fixedSize(horizontal: false, vertical: true)

            if !projects.isEmpty {
                Menu {
                    ForEach(projects) { project in
                        Button(project.name) {
                            Task {
                                await viewModel.selectProject(
                                    project.id,
                                    isConnected: isConnected,
                                    requiresRepair: requiresRepair,
                                    scope: scope,
                                    client: client,
                                    onUnauthorized: onUnauthorized
                                )
                            }
                        }
                    }
                } label: {
                    let currentName = projects.first { $0.id == viewModel.selectedProjectId }?.name ?? "프로젝트 선택"
                    HStack {
                        Label(currentName, systemImage: "folder")
                            .font(AgentFlowFont.ui.weight(.medium))
                            .foregroundStyle(palette.fg)
                        Spacer(minLength: 0)
                        Image(systemName: "chevron.down")
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .frame(minHeight: 44)
                    .agentFlowCard()
                }
                .accessibilityIdentifier("approved-memories-project-picker")
            }

            if let revokeNotice = viewModel.revokeNotice {
                InlineNotice(
                    tone: .done,
                    icon: "checkmark.circle",
                    title: "철회 반영됨",
                    detail: revokeNotice
                )
                .accessibilityIdentifier("approved-memories-revoke-notice")
            }

            if let revokeError = viewModel.revokeError {
                RefusalNoticeBanner(
                    title: "철회하지 못했습니다",
                    detail: revokeError.userFacingMessageKo
                )
                .accessibilityIdentifier("approved-memories-revoke-error")
            }

            SectionHeading(text: "승인한 기억")

            if viewModel.isLoadingMemories {
                ProgressView("승인한 기억을 불러오는 중…")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
            } else if let error = viewModel.memoriesError {
                RefusalNoticeBanner(
                    title: "승인 기억을 불러오지 못했습니다",
                    detail: error.userFacingMessageKo
                )
                .accessibilityIdentifier("approved-memories-error")
            } else if viewModel.memories.isEmpty {
                EmptyStateCard(
                    title: "승인한 기억이 없습니다",
                    detail: "전체 검색에서 '내 지시만'을 선택한 뒤 원문을 확인하고 승인할 수 있습니다."
                )
                .accessibilityIdentifier("approved-memories-empty")
            } else {
                ForEach(viewModel.memories) { memory in
                    memoryRow(memory, palette: palette)
                }
            }

            SectionHeading(text: "회상 감사 기록")

            if viewModel.isLoadingAudit {
                ProgressView("감사 기록을 불러오는 중…")
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(AgentFlowSpace.u3)
                    .agentFlowCard()
            } else if let auditError = viewModel.auditError {
                InlineNotice(
                    tone: .idle,
                    icon: "info.circle",
                    title: "감사 기록을 불러오지 못했습니다",
                    detail: auditError.userFacingMessageKo
                )
                .accessibilityIdentifier("recall-audit-error")
            } else if viewModel.auditEntries.isEmpty {
                Text("최근 회상 감사 기록이 없습니다.")
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .padding(AgentFlowSpace.u3)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .agentFlowCard()
            } else {
                VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
                    Text("감사 기록에는 원문이나 토큰 없이 식별자·시각·결정·사유만 저장됩니다.")
                        .font(AgentFlowFont.xxxs)
                        .foregroundStyle(palette.fg3)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(viewModel.auditEntries.prefix(20)) { entry in
                        VStack(alignment: .leading, spacing: AgentFlowSpace.u0_5) {
                            HStack(spacing: AgentFlowSpace.u2) {
                                Text(entry.actionLabelKo)
                                    .font(AgentFlowFont.xxs.weight(.semibold))
                                    .foregroundStyle(palette.fg)
                                StatusPill(
                                    text: entry.decisionLabelKo,
                                    tone: entry.decision == "allow" ? .done : (entry.decision == "revoke" ? .needs : .failed)
                                )
                                Spacer(minLength: 0)
                            }
                            Text("\(UserFacingCopy.formatIsoDateTimeKo(entry.at)) · \(UserFacingCopy.actorLabelKo(entry.actor))")
                                .font(AgentFlowFont.xxxs)
                                .foregroundStyle(palette.fg3)
                                .fixedSize(horizontal: false, vertical: true)
                            if let reasonCode = entry.reasonCode, !reasonCode.isEmpty {
                                Text("사유: \(ConversationRecallPolicy.skippedReasonLabelKo(reasonCode))")
                                    .font(AgentFlowFont.xxxs)
                                    .foregroundStyle(palette.fg2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }
                        .padding(AgentFlowSpace.u2_5)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .agentFlowCard()
                    }
                }
                .accessibilityIdentifier("recall-audit-list")
            }
        }
        .alert(
            "이 기억을 철회할까요?",
            isPresented: Binding(
                get: { viewModel.pendingRevokeMemory != nil },
                set: { if !$0 { viewModel.cancelRevoke() } }
            ),
            presenting: viewModel.pendingRevokeMemory
        ) { targetMemory in
            Button("철회 확인", role: .destructive) {
                let confirmed = targetMemory
                Task {
                    _ = await viewModel.confirmRevoke(
                        confirmed,
                        isConnected: isConnected,
                        requiresRepair: requiresRepair,
                        scope: scope,
                        client: client,
                        onUnauthorized: onUnauthorized
                    )
                }
            }
            Button("취소", role: .cancel) {
                viewModel.cancelRevoke()
            }
        } message: { _ in
            Text("철회하면 원래 대화는 남고 이후 새 대화에는 들어가지 않습니다. 이미 보낸 요청에서는 회수되지 않습니다.")
        }
    }

    private func memoryRow(_ memory: RecallMemory, palette: AgentFlowPalette) -> some View {
        let verifiedSource = viewModel.verifiedSourceByMemoryId[memory.memoryId]
        let sourceError = viewModel.sourceErrorByMemoryId[memory.memoryId]
        let isLoadingSource = viewModel.loadingSourceMemoryIds.contains(memory.memoryId)
        let statusTone: StatusTone = switch memory.status {
        case .active: .done
        case .revoked: .failed
        case .superseded, .invalidated: .needs
        }

        return VStack(alignment: .leading, spacing: AgentFlowSpace.u2) {
            HStack(spacing: AgentFlowSpace.u2) {
                StatusPill(text: memory.status.labelKo, tone: statusTone)
                if memory.pinned { KindTag("고정") }
                KindTag("판 \(memory.contentRevision)")
                Spacer(minLength: 0)
            }
            Text("승인 \(UserFacingCopy.formatIsoDateTimeKo(memory.approvedAt)) · \(memory.visibilityLabelKo)")
                .font(AgentFlowFont.xxxs)
                .foregroundStyle(palette.fg3)
                .fixedSize(horizontal: false, vertical: true)
            if let reason = memory.statusReason, !reason.isEmpty {
                Text("상태 사유: \(ConversationRecallPolicy.skippedReasonLabelKo(reason))")
                    .font(AgentFlowFont.xxxs)
                    .foregroundStyle(palette.fg2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let verifiedSource {
                Text(verifiedSource.text)
                    .font(AgentFlowFont.ui)
                    .foregroundStyle(palette.fg)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let sourceError {
                Text(sourceError.userFacingMessageKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.failed)
                    .fixedSize(horizontal: false, vertical: true)
            }

            HStack(spacing: AgentFlowSpace.u2) {
                if verifiedSource == nil {
                    Button {
                        Task {
                            await viewModel.loadSource(
                                for: memory,
                                client: client,
                                onUnauthorized: onUnauthorized
                            )
                        }
                    } label: {
                        HStack(spacing: AgentFlowSpace.u1) {
                            if isLoadingSource { ProgressView().controlSize(.small) }
                            Text("원문 확인")
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg2)
                        .padding(.horizontal, AgentFlowSpace.u3)
                        .frame(minHeight: 44)
                        .background(
                            RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                .fill(palette.s2)
                        )
                    }
                    .buttonStyle(.plain)
                    .disabled(isLoadingSource)
                    .accessibilityIdentifier("approved-memory-source-\(memory.memoryId)")
                }

                if memory.isActive {
                    Button {
                        viewModel.requestRevoke(memory)
                    } label: {
                        Text("철회")
                            .font(AgentFlowFont.xxs.weight(.semibold))
                            .foregroundStyle(palette.failed)
                            .padding(.horizontal, AgentFlowSpace.u3)
                            .frame(minHeight: 44)
                            .background(
                                RoundedRectangle(cornerRadius: AgentFlowRadius.sm, style: .continuous)
                                    .fill(palette.s2)
                            )
                    }
                    .buttonStyle(.plain)
                    .disabled(!viewModel.canEditWorkspace || viewModel.isRevoking)
                    .accessibilityIdentifier("approved-memory-revoke-\(memory.memoryId)")
                }
            }
        }
        .padding(AgentFlowSpace.u3)
        .frame(maxWidth: .infinity, alignment: .leading)
        .agentFlowCard()
        .accessibilityIdentifier("approved-memory-row-\(memory.memoryId)")
    }
}
