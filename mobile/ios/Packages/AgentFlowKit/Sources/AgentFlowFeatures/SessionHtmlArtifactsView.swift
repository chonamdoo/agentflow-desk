import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@Observable
@MainActor
public final class SessionHtmlArtifactsModel {
    public static let maxAutoRetriesPerArtifact = 2

    public private(set) var currentScope: SessionHtmlArtifactScope?
    public private(set) var groupedByItem: [String: [SessionArtifact]] = [:]
    public private(set) var previewsByArtifactId: [String: SessionHtmlArtifactPreview] = [:]
    public private(set) var errorsByArtifactId: [String: SessionHtmlArtifactPreviewError] = [:]
    public private(set) var loadingArtifactIds: Set<String> = []
    public private(set) var expandedArtifactId: String?
    public private(set) var rawModeArtifactIds: Set<String> = []
    public private(set) var isLoadingList = false
    public private(set) var hasLoadedList = false
    public private(set) var listErrorMessage: String?
    public private(set) var listRetryNonce: UInt64 = 0
    public private(set) var authRevokedScope: SessionHtmlArtifactScope?

    @ObservationIgnored private var generation: UInt64 = 0
    @ObservationIgnored private var lastLoadedRefreshToken: UInt64?
    @ObservationIgnored private var retryNonceByArtifactId: [String: UInt64] = [:]
    @ObservationIgnored private var autoRetryCountByArtifactId: [String: Int] = [:]
    @ObservationIgnored private var fingerprintsByArtifactId: [String: String] = [:]

    private static let authLossCodes: Set<String> = [
        "mobile_readonly",
        "readonly_forbidden",
        "forbidden_origin",
        "token_revoked",
        "device_revoked",
        "session_expired",
        "mobile_scope_denied",
        "project_forbidden",
        "forbidden",
        "unauthorized",
        "sign_in_required"
    ]

    public init() {}

    public func handleHostDisappear() {
        if expandedArtifactId != nil {
            isLoadingList = false
        } else {
            invalidateAll()
        }
    }

    public func syncScope(_ scope: SessionHtmlArtifactScope) {
        if let authRevokedScope, authRevokedScope != scope {
            self.authRevokedScope = nil
        }
        if currentScope != scope {
            invalidateAll()
            currentScope = scope
        } else if !scope.canLoad {
            invalidateAll()
        }
    }

    public func isAuthRevoked(for scope: SessionHtmlArtifactScope) -> Bool {
        authRevokedScope == scope
    }

    public func invalidateForAuthRevocation() {
        authRevokedScope = currentScope
        invalidateAll()
    }

    public func invalidateAll() {
        generation &+= 1
        groupedByItem.removeAll()
        previewsByArtifactId.removeAll()
        errorsByArtifactId.removeAll()
        loadingArtifactIds.removeAll()
        retryNonceByArtifactId.removeAll()
        autoRetryCountByArtifactId.removeAll()
        fingerprintsByArtifactId.removeAll()
        expandedArtifactId = nil
        rawModeArtifactIds.removeAll()
        isLoadingList = false
        hasLoadedList = false
        listErrorMessage = nil
        lastLoadedRefreshToken = nil
    }

    public func retryList() {
        guard let currentScope,
              currentScope.canLoad,
              !isAuthRevoked(for: currentScope) else {
            return
        }
        listErrorMessage = nil
        listRetryNonce &+= 1
    }

    public func retryNonce(for artifactId: String) -> UInt64 {
        retryNonceByArtifactId[artifactId, default: 0]
    }

    public func retryPreview(_ artifactId: String) {
        guard let currentScope,
              currentScope.canLoad,
              !isAuthRevoked(for: currentScope),
              let error = errorsByArtifactId[artifactId],
              error.isRetryable else {
            return
        }
        errorsByArtifactId.removeValue(forKey: artifactId)
        autoRetryCountByArtifactId.removeValue(forKey: artifactId)
        retryNonceByArtifactId[artifactId, default: 0] &+= 1
    }

    public func loadList(
        scope: SessionHtmlArtifactScope,
        refreshToken: UInt64 = 0,
        force: Bool = false,
        fetcher: @escaping @Sendable (String) async throws -> [SessionArtifact]
    ) async {
        syncScope(scope)
        guard scope.canLoad else {
            invalidateAll()
            return
        }
        guard !isAuthRevoked(for: scope) else {
            return
        }
        if !force, hasLoadedList, lastLoadedRefreshToken == refreshToken {
            return
        }
        let requestGen = generation
        isLoadingList = true
        do {
            let artifacts = try await fetcher(scope.sessionId)
            guard !Task.isCancelled,
                  generation == requestGen,
                  currentScope == scope,
                  scope.canLoad,
                  !isAuthRevoked(for: scope) else {
                return
            }
            let nextGrouped = SessionHtmlArtifactPolicy.groupByItem(
                artifacts,
                sessionId: scope.sessionId
            )
            var nextFingerprints: [String: String] = [:]
            for list in nextGrouped.values {
                for artifact in list {
                    nextFingerprints[artifact.id] = SessionHtmlArtifactPolicy.fingerprint(for: artifact)
                }
            }
            let isRefresh = force || (hasLoadedList && lastLoadedRefreshToken != refreshToken)
            groupedByItem = nextGrouped
            pruneInvalidArtifacts(nextFingerprints: nextFingerprints)
            fingerprintsByArtifactId = nextFingerprints
            if isRefresh {
                clearRetryableErrorsForRefresh(manual: force)
            }
            listErrorMessage = nil
            hasLoadedList = true
            lastLoadedRefreshToken = refreshToken
            isLoadingList = false
        } catch is CancellationError {
            if generation == requestGen {
                isLoadingList = false
            }
        } catch {
            guard !Task.isCancelled,
                  generation == requestGen,
                  currentScope == scope,
                  !isAuthRevoked(for: scope) else {
                return
            }
            if Self.isAuthLossError(error) {
                invalidateForAuthRevocation()
                return
            }
            listErrorMessage = "HTML 결과 목록을 불러오지 못했어요. 잠시 후 다시 시도해 주세요."
            isLoadingList = false
        }
    }

    public func loadPreview(
        for artifact: SessionArtifact,
        scope: SessionHtmlArtifactScope,
        itemId: String,
        threadId: String? = nil,
        fetcher: @escaping @Sendable (String, String, String) async throws -> SessionHtmlArtifactPreview
    ) async {
        syncScope(scope)
        let expectedFingerprint = SessionHtmlArtifactPolicy.fingerprint(for: artifact)
        guard scope.canLoad,
              !isAuthRevoked(for: scope),
              SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(
                  artifact,
                  sessionId: scope.sessionId,
                  threadId: threadId,
                  requireThreadId: threadId != nil
              ),
              artifact.itemId == itemId,
              groupedByItem[itemId]?.contains(where: {
                  $0.id == artifact.id && SessionHtmlArtifactPolicy.fingerprint(for: $0) == expectedFingerprint
              }) == true else {
            dropArtifact(artifact.id)
            return
        }
        if artifact.sizeBytes > SessionHtmlArtifactPolicy.maxPreviewBytes {
            loadingArtifactIds.remove(artifact.id)
            dropPreviewPresentation(artifact.id)
            errorsByArtifactId[artifact.id] = .tooLarge
            return
        }
        if previewsByArtifactId[artifact.id] != nil || errorsByArtifactId[artifact.id] != nil {
            return
        }
        let requestGen = generation
        loadingArtifactIds.insert(artifact.id)
        errorsByArtifactId.removeValue(forKey: artifact.id)
        do {
            let preview = try await fetcher(artifact.id, scope.sessionId, itemId)
            let validated = try SessionHtmlArtifactPolicy.validatePreviewPayload(
                preview,
                expectedArtifactId: artifact.id,
                expectedSessionId: scope.sessionId,
                expectedItemId: itemId
            )
            guard isCurrentPreviewRequest(
                generation: requestGen,
                scope: scope,
                itemId: itemId,
                artifactId: artifact.id,
                fingerprint: expectedFingerprint
            ) else {
                return
            }
            loadingArtifactIds.remove(artifact.id)
            errorsByArtifactId.removeValue(forKey: artifact.id)
            autoRetryCountByArtifactId.removeValue(forKey: artifact.id)
            previewsByArtifactId[artifact.id] = validated
        } catch is CancellationError {
            if generation == requestGen {
                loadingArtifactIds.remove(artifact.id)
            }
        } catch let previewError as SessionHtmlArtifactPreviewError {
            if Self.isAuthLossPreviewError(previewError) {
                if !Task.isCancelled, generation == requestGen, currentScope == scope, !isAuthRevoked(for: scope) {
                    invalidateForAuthRevocation()
                }
                return
            }
            guard isCurrentPreviewRequest(
                generation: requestGen,
                scope: scope,
                itemId: itemId,
                artifactId: artifact.id,
                fingerprint: expectedFingerprint
            ) else {
                return
            }
            loadingArtifactIds.remove(artifact.id)
            dropPreviewPresentation(artifact.id)
            errorsByArtifactId[artifact.id] = previewError
        } catch {
            if Self.isAuthLossError(error) {
                if !Task.isCancelled, generation == requestGen, currentScope == scope, !isAuthRevoked(for: scope) {
                    invalidateForAuthRevocation()
                }
                return
            }
            guard isCurrentPreviewRequest(
                generation: requestGen,
                scope: scope,
                itemId: itemId,
                artifactId: artifact.id,
                fingerprint: expectedFingerprint
            ) else {
                return
            }
            loadingArtifactIds.remove(artifact.id)
            dropPreviewPresentation(artifact.id)
            errorsByArtifactId[artifact.id] = .failed(statusCode: nil, message: error.localizedDescription)
        }
    }

    public func setExpanded(_ expanded: Bool, for artifactId: String) {
        if expanded {
            guard currentScope?.canLoad == true,
                  previewsByArtifactId[artifactId] != nil else {
                expandedArtifactId = nil
                return
            }
            expandedArtifactId = artifactId
        } else if expandedArtifactId == artifactId {
            expandedArtifactId = nil
        }
    }

    public func setShowRaw(_ showRaw: Bool, for artifactId: String) {
        guard showRaw else {
            rawModeArtifactIds.remove(artifactId)
            return
        }
        guard currentScope?.canLoad == true,
              previewsByArtifactId[artifactId] != nil else {
            rawModeArtifactIds.remove(artifactId)
            return
        }
        rawModeArtifactIds.insert(artifactId)
    }

    public func isExpanded(_ artifactId: String) -> Bool {
        currentScope?.canLoad == true
            && previewsByArtifactId[artifactId] != nil
            && expandedArtifactId == artifactId
    }

    public func isShowingRaw(_ artifactId: String) -> Bool {
        currentScope?.canLoad == true
            && previewsByArtifactId[artifactId] != nil
            && rawModeArtifactIds.contains(artifactId)
    }

    public func dropArtifact(_ artifactId: String) {
        loadingArtifactIds.remove(artifactId)
        errorsByArtifactId.removeValue(forKey: artifactId)
        retryNonceByArtifactId.removeValue(forKey: artifactId)
        autoRetryCountByArtifactId.removeValue(forKey: artifactId)
        fingerprintsByArtifactId.removeValue(forKey: artifactId)
        dropPreviewPresentation(artifactId)
    }

    private func isCurrentPreviewRequest(
        generation requestGen: UInt64,
        scope: SessionHtmlArtifactScope,
        itemId: String,
        artifactId: String,
        fingerprint: String
    ) -> Bool {
        !Task.isCancelled
            && generation == requestGen
            && currentScope == scope
            && scope.canLoad
            && !isAuthRevoked(for: scope)
            && groupedByItem[itemId]?.contains(where: {
                $0.id == artifactId && SessionHtmlArtifactPolicy.fingerprint(for: $0) == fingerprint
            }) == true
    }

    private static func isAuthLossPreviewError(_ error: SessionHtmlArtifactPreviewError) -> Bool {
        switch error {
        case .unauthorized:
            return true
        case .forbidden(let code):
            guard let code else { return false }
            return authLossCodes.contains(code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
        default:
            return false
        }
    }

    private static func isAuthLossError(_ error: Error) -> Bool {
        switch error {
        case DomainError.unauthorized, DomainError.noActiveProfile:
            return true
        case DomainError.serverRefused(let code, _):
            return authLossCodes.contains(code.trimmingCharacters(in: .whitespacesAndNewlines).lowercased())
        default:
            return false
        }
    }

    private func clearRetryableErrorsForRefresh(manual: Bool) {
        let retryableIds = errorsByArtifactId.compactMap { id, error in
            error.isRetryable ? id : nil
        }
        for id in retryableIds {
            if manual {
                errorsByArtifactId.removeValue(forKey: id)
                autoRetryCountByArtifactId[id] = 0
                retryNonceByArtifactId[id, default: 0] &+= 1
                continue
            }
            let count = autoRetryCountByArtifactId[id, default: 0]
            guard count < Self.maxAutoRetriesPerArtifact else {
                continue
            }
            autoRetryCountByArtifactId[id] = count + 1
            errorsByArtifactId.removeValue(forKey: id)
            retryNonceByArtifactId[id, default: 0] &+= 1
        }
    }

    private func dropPreviewPresentation(_ artifactId: String) {
        previewsByArtifactId.removeValue(forKey: artifactId)
        rawModeArtifactIds.remove(artifactId)
        if expandedArtifactId == artifactId {
            expandedArtifactId = nil
        }
    }

    private func pruneInvalidArtifacts(nextFingerprints: [String: String]) {
        let existingIds = Set(previewsByArtifactId.keys)
            .union(errorsByArtifactId.keys)
            .union(loadingArtifactIds)
            .union(rawModeArtifactIds)
            .union(fingerprintsByArtifactId.keys)
            .union(expandedArtifactId.map { [$0] } ?? [])
        for staleId in existingIds {
            guard let nextFingerprint = nextFingerprints[staleId] else {
                dropArtifact(staleId)
                continue
            }
            if let previousFingerprint = fingerprintsByArtifactId[staleId],
               previousFingerprint != nextFingerprint {
                dropArtifact(staleId)
            }
        }
    }
}

struct SessionHtmlArtifactsLifecycle: ViewModifier {
    @Environment(\.colorScheme) private var colorScheme
    @State private var lastHandledListRetryNonce: UInt64 = 0
    let model: SessionHtmlArtifactsModel
    let scope: SessionHtmlArtifactScope
    let refreshToken: UInt64
    let workspace: WorkspaceClient?

    static func refreshKey(
        scope: SessionHtmlArtifactScope,
        refreshToken: UInt64,
        listRetryNonce: UInt64
    ) -> String {
        "\(scope.identityKey)|\(refreshToken)|\(listRetryNonce)"
    }

    static func consumeManualRetry(
        currentNonce: UInt64,
        lastHandledNonce: inout UInt64
    ) -> Bool {
        let isManual = currentNonce != lastHandledNonce
        lastHandledNonce = currentNonce
        return isManual
    }

    private var refreshKey: String {
        Self.refreshKey(
            scope: scope,
            refreshToken: refreshToken,
            listRetryNonce: model.listRetryNonce
        )
    }

    func body(content: Content) -> some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        content
            .safeAreaInset(edge: .top, spacing: 0) {
                if scope.canLoad, !model.isAuthRevoked(for: scope), let listError = model.listErrorMessage {
                    HStack(spacing: AgentFlowSpace.u2) {
                        Text(listError)
                            .font(AgentFlowFont.xxs)
                            .foregroundStyle(palette.fg3)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Button("다시 시도") {
                            model.retryList()
                        }
                        .font(AgentFlowFont.xxs.weight(.semibold))
                        .foregroundStyle(palette.fg)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: false)
                        .frame(minHeight: AgentFlowComponentSize.controlMd)
                        .accessibilityIdentifier("session-html-list-retry")
                    }
                    .padding(.horizontal, AgentFlowSpace.u3)
                    .padding(.vertical, AgentFlowSpace.u2)
                    .background(palette.s2)
                    .overlay(alignment: .bottom) {
                        Rectangle().fill(palette.line).frame(height: 1)
                    }
                    .accessibilityIdentifier("session-html-list-error")
                }
            }
            .onChange(of: scope, initial: true) { _, nextScope in
                lastHandledListRetryNonce = model.listRetryNonce
                model.syncScope(nextScope)
            }
            .onDisappear {
                model.handleHostDisappear()
            }
            .task(id: refreshKey) {
                guard scope.canLoad, let workspace else {
                    model.invalidateAll()
                    return
                }
                guard !model.isAuthRevoked(for: scope) else {
                    lastHandledListRetryNonce = model.listRetryNonce
                    return
                }
                let isManualRetry = Self.consumeManualRetry(
                    currentNonce: model.listRetryNonce,
                    lastHandledNonce: &lastHandledListRetryNonce
                )
                await model.loadList(
                    scope: scope,
                    refreshToken: refreshToken,
                    force: isManualRetry
                ) { reqSessionId in
                    try await workspace.listSessionArtifacts(sessionId: reqSessionId)
                }
            }
    }
}

struct SessionHtmlArtifactCardsView: View {
    @Environment(\.colorScheme) private var colorScheme
    let artifacts: [SessionArtifact]
    let sessionId: String
    let threadId: String?
    let itemId: String
    let scope: SessionHtmlArtifactScope
    let model: SessionHtmlArtifactsModel
    let workspace: WorkspaceClient?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let validArtifacts = artifacts.filter {
            SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(
                $0,
                sessionId: sessionId,
                threadId: threadId,
                requireThreadId: true
            ) && $0.itemId == itemId
        }
        if scope.canLoad, !model.isAuthRevoked(for: scope), !validArtifacts.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ForEach(validArtifacts) { artifact in
                    let fingerprint = SessionHtmlArtifactPolicy.fingerprint(for: artifact)
                    let cardKey = "\(scope.identityKey)|\(threadId ?? "")|\(itemId)|\(fingerprint)"
                    let taskKey = "\(cardKey)|\(model.retryNonce(for: artifact.id))"
                    cardRow(artifact: artifact, palette: palette)
                        .id(cardKey)
                        .task(id: taskKey) {
                            guard let workspace else {
                                model.dropArtifact(artifact.id)
                                return
                            }
                            await model.loadPreview(
                                for: artifact,
                                scope: scope,
                                itemId: itemId,
                                threadId: threadId
                            ) { artifactId, reqSessionId, reqItemId in
                                try await workspace.fetchArtifactHtmlPreview(
                                    artifactId: artifactId,
                                    sessionId: reqSessionId,
                                    itemId: reqItemId
                                )
                            }
                        }
                }
            }
            .padding(.top, AgentFlowSpace.u1_5)
            .accessibilityIdentifier("session-html-artifacts")
        }
    }

    @ViewBuilder
    private func cardRow(artifact: SessionArtifact, palette: AgentFlowPalette) -> some View {
        if let error = model.errorsByArtifactId[artifact.id] {
            HStack(spacing: AgentFlowSpace.u2) {
                Text(error.userMessageKo)
                    .font(AgentFlowFont.xxs)
                    .foregroundStyle(palette.fg3)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if error.isRetryable {
                    Button("다시 시도") {
                        model.retryPreview(artifact.id)
                    }
                    .font(AgentFlowFont.xxs.weight(.semibold))
                    .foregroundStyle(palette.fg)
                    .lineLimit(1)
                    .fixedSize(horizontal: true, vertical: false)
                    .frame(minHeight: AgentFlowComponentSize.controlMd)
                    .accessibilityIdentifier("session-html-artifact-retry")
                }
            }
            .padding(.horizontal, AgentFlowSpace.u3)
            .padding(.vertical, AgentFlowSpace.u2)
            .background(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .fill(palette.s2)
            )
            .overlay(
                RoundedRectangle(cornerRadius: AgentFlowRadius.md, style: .continuous)
                    .stroke(palette.line, lineWidth: 1)
            )
            .accessibilityIdentifier("session-html-artifact-error")
        } else if let preview = model.previewsByArtifactId[artifact.id] {
            HtmlResultCardView(
                title: preview.title,
                rawSource: preview.rawSource,
                htmlPreview: preview.htmlPreview,
                showRaw: Binding(
                    get: { model.isShowingRaw(artifact.id) },
                    set: { model.setShowRaw($0, for: artifact.id) }
                ),
                expanded: Binding(
                    get: { model.isExpanded(artifact.id) },
                    set: { model.setExpanded($0, for: artifact.id) }
                )
            )
            .accessibilityIdentifier("session-html-artifact")
        } else {
            Text("HTML 결과를 확인하고 있어요…")
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .accessibilityIdentifier("session-html-artifact-loading")
        }
    }
}
