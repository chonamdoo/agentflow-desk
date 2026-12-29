import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import Observation
import SwiftUI

@Observable
@MainActor
public final class SessionHtmlArtifactsModel {
    public private(set) var currentScope: SessionHtmlArtifactScope?
    public private(set) var groupedByItem: [String: [SessionArtifact]] = [:]
    public private(set) var previewsByArtifactId: [String: SessionHtmlArtifactPreview] = [:]
    public private(set) var errorsByArtifactId: [String: SessionHtmlArtifactPreviewError] = [:]
    public private(set) var loadingArtifactIds: Set<String> = []
    public private(set) var expandedArtifactId: String?
    public private(set) var rawModeArtifactIds: Set<String> = []
    public private(set) var isLoadingList = false
    public private(set) var hasLoadedList = false

    @ObservationIgnored private var generation: UInt64 = 0
    @ObservationIgnored private var lastLoadedRefreshToken: UInt64?
    @ObservationIgnored private var activeListTask: Task<Void, Never>?
    @ObservationIgnored private var activePreviewTasks: [String: Task<Void, Never>] = [:]

    public init() {}

    public func syncScope(_ scope: SessionHtmlArtifactScope) {
        if currentScope != scope {
            invalidateAll()
            currentScope = scope
        } else if !scope.canLoad {
            invalidateAll()
        }
    }

    public func invalidateAll() {
        generation &+= 1
        activeListTask?.cancel()
        activeListTask = nil
        for task in activePreviewTasks.values {
            task.cancel()
        }
        activePreviewTasks.removeAll()
        groupedByItem.removeAll()
        previewsByArtifactId.removeAll()
        errorsByArtifactId.removeAll()
        loadingArtifactIds.removeAll()
        expandedArtifactId = nil
        rawModeArtifactIds.removeAll()
        isLoadingList = false
        hasLoadedList = false
        lastLoadedRefreshToken = nil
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
        if !force, hasLoadedList, lastLoadedRefreshToken == refreshToken {
            return
        }
        activeListTask?.cancel()
        let requestGen = generation
        isLoadingList = true
        do {
            let artifacts = try await fetcher(scope.sessionId)
            guard !Task.isCancelled,
                  generation == requestGen,
                  currentScope == scope,
                  scope.canLoad else {
                return
            }
            let nextGrouped = SessionHtmlArtifactPolicy.groupByItem(
                artifacts,
                sessionId: scope.sessionId
            )
            let validIds = Set(nextGrouped.values.flatMap { $0.map(\.id) })
            groupedByItem = nextGrouped
            pruneInvalidArtifacts(keeping: validIds)
            hasLoadedList = true
            lastLoadedRefreshToken = refreshToken
            isLoadingList = false
        } catch is CancellationError {
            if generation == requestGen {
                isLoadingList = false
            }
        } catch DomainError.unauthorized {
            if generation == requestGen {
                invalidateAll()
            }
        } catch DomainError.noActiveProfile {
            if generation == requestGen {
                invalidateAll()
            }
        } catch {
            guard !Task.isCancelled, generation == requestGen, currentScope == scope else {
                return
            }
            clearArtifactContent()
            isLoadingList = false
        }
    }

    public func loadPreview(
        for artifact: SessionArtifact,
        scope: SessionHtmlArtifactScope,
        itemId: String,
        fetcher: @escaping @Sendable (String, String, String) async throws -> SessionHtmlArtifactPreview
    ) async {
        syncScope(scope)
        guard scope.canLoad,
              SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact(artifact, sessionId: scope.sessionId),
              artifact.itemId?.trimmingCharacters(in: .whitespacesAndNewlines) == itemId,
              groupedByItem[itemId]?.contains(where: { $0.id == artifact.id }) == true else {
            dropArtifact(artifact.id)
            return
        }
        if previewsByArtifactId[artifact.id] != nil || errorsByArtifactId[artifact.id] != nil {
            return
        }
        activePreviewTasks[artifact.id]?.cancel()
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
            guard !Task.isCancelled,
                  generation == requestGen,
                  currentScope == scope,
                  scope.canLoad,
                  groupedByItem[itemId]?.contains(where: { $0.id == artifact.id }) == true else {
                return
            }
            loadingArtifactIds.remove(artifact.id)
            errorsByArtifactId.removeValue(forKey: artifact.id)
            previewsByArtifactId[artifact.id] = validated
        } catch is CancellationError {
            if generation == requestGen {
                loadingArtifactIds.remove(artifact.id)
            }
        } catch let previewError as SessionHtmlArtifactPreviewError {
            guard !Task.isCancelled, generation == requestGen, currentScope == scope else {
                return
            }
            if case .unauthorized = previewError {
                invalidateAll()
                return
            }
            loadingArtifactIds.remove(artifact.id)
            dropPreviewPresentation(artifact.id)
            errorsByArtifactId[artifact.id] = previewError
        } catch DomainError.unauthorized {
            if generation == requestGen {
                invalidateAll()
            }
        } catch DomainError.noActiveProfile {
            if generation == requestGen {
                invalidateAll()
            }
        } catch {
            guard !Task.isCancelled, generation == requestGen, currentScope == scope else {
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
        activePreviewTasks[artifactId]?.cancel()
        activePreviewTasks.removeValue(forKey: artifactId)
        loadingArtifactIds.remove(artifactId)
        errorsByArtifactId.removeValue(forKey: artifactId)
        dropPreviewPresentation(artifactId)
    }

    private func dropPreviewPresentation(_ artifactId: String) {
        previewsByArtifactId.removeValue(forKey: artifactId)
        rawModeArtifactIds.remove(artifactId)
        if expandedArtifactId == artifactId {
            expandedArtifactId = nil
        }
    }

    private func clearArtifactContent() {
        for task in activePreviewTasks.values {
            task.cancel()
        }
        activePreviewTasks.removeAll()
        groupedByItem.removeAll()
        previewsByArtifactId.removeAll()
        errorsByArtifactId.removeAll()
        loadingArtifactIds.removeAll()
        expandedArtifactId = nil
        rawModeArtifactIds.removeAll()
    }

    private func pruneInvalidArtifacts(keeping validIds: Set<String>) {
        let existingIds = Set(previewsByArtifactId.keys)
            .union(errorsByArtifactId.keys)
            .union(loadingArtifactIds)
            .union(rawModeArtifactIds)
            .union(expandedArtifactId.map { [$0] } ?? [])
        for staleId in existingIds where !validIds.contains(staleId) {
            dropArtifact(staleId)
        }
    }
}

struct SessionHtmlArtifactsLifecycle: ViewModifier {
    let model: SessionHtmlArtifactsModel
    let scope: SessionHtmlArtifactScope
    let refreshToken: UInt64
    let workspace: WorkspaceClient?

    private var refreshKey: String {
        "\(scope.identityKey)|\(refreshToken)"
    }

    func body(content: Content) -> some View {
        content
            .onChange(of: scope, initial: true) { _, nextScope in
                model.syncScope(nextScope)
            }
            .onDisappear {
                model.invalidateAll()
            }
            .task(id: refreshKey) {
                guard scope.canLoad, let workspace else {
                    model.invalidateAll()
                    return
                }
                await model.loadList(
                    scope: scope,
                    refreshToken: refreshToken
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
    let itemId: String
    let scope: SessionHtmlArtifactScope
    let model: SessionHtmlArtifactsModel
    let workspace: WorkspaceClient?

    var body: some View {
        let palette = AgentFlowPalette.resolved(for: colorScheme)
        let validArtifacts = artifacts.filter {
            SessionHtmlArtifactPolicy.isAttributedHtmlTurnArtifact($0, sessionId: sessionId)
                && $0.itemId?.trimmingCharacters(in: .whitespacesAndNewlines) == itemId
        }
        if scope.canLoad, !validArtifacts.isEmpty {
            VStack(alignment: .leading, spacing: AgentFlowSpace.u3) {
                ForEach(validArtifacts) { artifact in
                    let cardKey = "\(scope.identityKey)|\(itemId)|\(artifact.id)"
                    cardRow(artifact: artifact, palette: palette)
                        .id(cardKey)
                        .task(id: cardKey) {
                            guard let workspace else {
                                model.dropArtifact(artifact.id)
                                return
                            }
                            await model.loadPreview(
                                for: artifact,
                                scope: scope,
                                itemId: itemId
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
            Text(error.userMessageKo)
                .font(AgentFlowFont.xxs)
                .foregroundStyle(palette.fg3)
                .frame(maxWidth: .infinity, alignment: .leading)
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
