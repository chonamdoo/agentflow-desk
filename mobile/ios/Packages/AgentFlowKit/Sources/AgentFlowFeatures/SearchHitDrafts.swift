import AgentFlowDomain

@MainActor
private final class SearchHitFetch {
    var current: SessionDetailFetch?

    func detail(_ sessionId: String) async throws -> ProjectSessionDetail {
        guard let current else { throw DomainError.noActiveProfile }
        return try await current(sessionId)
    }
}

extension AppStores {
    static func searchHitStores(
        sharingDraftsWith shared: ProjectSessionStore,
        makeStore: (@escaping SessionDetailFetch) -> ProjectSessionStore
    ) -> @MainActor (@escaping SessionDetailFetch) -> ProjectSessionStore {
        let fetch = SearchHitFetch()
        let store = makeStore { try await fetch.detail($0) }
        shared.onReduced = { [weak shared, weak store] intent, previous in
            guard let shared, let store else { return }
            switch intent {
            case .resetForConnectionChange, .clearSubagentControls:
                store.send(intent)
            default:
                Self.mirrorDraft(from: shared, to: store, after: intent, previous: previous)
            }
            Self.mirrorSending(from: shared, to: store, previous: previous)
        }
        store.onReduced = { [weak shared, weak store] intent, previous in
            guard let shared, let store else { return }
            Self.mirrorDraft(from: store, to: shared, after: intent, previous: previous)
            Self.mirrorSending(from: store, to: shared, previous: previous)
        }
        return { next in
            fetch.current = next
            return store
        }
    }

    private static func mirrorSending(
        from source: ProjectSessionStore,
        to target: ProjectSessionStore,
        previous: ProjectSessionState
    ) {
        let sending = source.state.sessionsSendingHere
        guard sending != previous.sessionsSendingHere else { return }
        target.send(.adoptSendingElsewhere(sending))
    }

    private static func mirrorDraft(
        from source: ProjectSessionStore,
        to target: ProjectSessionStore,
        after intent: ProjectSessionIntent,
        previous: ProjectSessionState
    ) {
        switch intent {
        case .updateComposer, .updateAttachments, .attachMaterial, .clearAttachedMaterial:
            let state = source.state
            target.send(.adoptDraft(
                sessionId: state.sessionId,
                draft: ComposerDraftSnapshot(
                    text: state.composerText,
                    attachments: state.attachments,
                    attachedMaterial: state.attachedMaterial
                )
            ))
        case .messageSent(let sessionId, _, let sendToken), .compactSucceeded(let sessionId, let sendToken):
            let sent = previous.pendingSubmissionsBySessionId[sessionId]?.first { $0.sendToken == sendToken }
            if let sent { target.send(.reconcileSentDraft(sessionId: sessionId, submission: sent)) }
        default:
            return
        }
    }
}
