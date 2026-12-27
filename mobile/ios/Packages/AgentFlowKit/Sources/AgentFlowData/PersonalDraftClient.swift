import AgentFlowAGUI
import AgentFlowDomain
import Foundation
import os

package struct PersonalDraftSource: Sendable, Equatable {
    let id: UUID
    package let identity: ReplyStyleContext
    package let requestId: String
    package let body: String
}

package struct StyledPersonalDraft: Sendable, Equatable {
    package let body: String
    package let examples: [String]

    package init(body: String, examples: [String]) {
        self.body = body
        self.examples = examples
    }
}

package enum PersonalDraftFailure: Error, Equatable {
    case denied
    case rejected
    case invalidReply
    case unconfirmed
    case refused(String)

    init(status: Int, code: String?) {
        let code = code ?? ""
        if [401, 403, 503].contains(status) {
            self = .denied
        } else if code.hasPrefix("draft_") || code.hasPrefix("style_facts_") {
            self = .refused(code)
        } else if status == 400 || status == 422 {
            self = .rejected
        } else if code.hasPrefix("style_") {
            self = .refused(code)
        } else {
            self = .unconfirmed
        }
    }
}

package final class PersonalSendPermit: Sendable {
    private enum State { case waiting, sent, withdrawn }

    private let state = OSAllocatedUnfairLock(initialState: State.waiting)

    package init() {}

    package func claim() throws {
        let claimed = state.withLock { current in
            guard current == .waiting else { return false }
            current = .sent
            return true
        }
        guard claimed else { throw CancellationError() }
    }

    package func withdraw() -> Bool {
        state.withLock { current in
            guard current != .sent else { return false }
            current = .withdrawn
            return true
        }
    }
}

package protocol PersonalDraftAccess: Sendable {
    func replyStyle(_ action: ReplyStyleAction) async throws -> ReplyStyleSettings
    func createPersonalDraft(
        _ settings: ReplyStyleSettings, key: String, input: String, permit: PersonalSendPermit
    ) async throws -> PersonalDraftSource
    func applyPersonalStyle(
        _ settings: ReplyStyleSettings, to draft: PersonalDraftSource, permit: PersonalSendPermit
    ) async throws -> StyledPersonalDraft
    func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String]
}

extension WorkspaceClient: PersonalDraftAccess {
    private static let noticeSession = URLSessionAgUiStreamClient.makeStreamSession()

    package func personalAssistNotices() -> AsyncStream<PersonalAssistNotice> {
        let client = realtime ?? LiveDeskRoomRealtimeClient(profileStore: profiles, session: Self.noticeSession)
        return client.streamPersonalAssistNotices()
    }

    package func createPersonalDraft(
        _ settings: ReplyStyleSettings, key: String, input: String, permit: PersonalSendPermit
    ) async throws -> PersonalDraftSource {
        guard settings.canRequestDraft(input) else { throw PersonalDraftFailure.rejected }
        struct Created: Decodable, Sendable {
            let requestId: String
            let draft: String
        }
        return try await withDraftAccess { session in
            try await verifyDraftOwner(settings.identity, session)
            let reply: Created = try await postDraft(
                settings.identity, session, path: "/api/personal-assist/drafts",
                body: ["clientRequestId": key, "input": input], permit: permit
            )
            try await verifyDraftOwner(settings.identity, session)
            guard ReplyStyleContext.validPathId(reply.requestId),!Self.blank(reply.draft) else {
                throw PersonalDraftFailure.invalidReply
            }
            return PersonalDraftSource(id: UUID(), identity: settings.identity, requestId: reply.requestId, body: reply.draft)
        }
    }

    package func applyPersonalStyle(
        _ settings: ReplyStyleSettings, to draft: PersonalDraftSource, permit: PersonalSendPermit
    ) async throws -> StyledPersonalDraft {
        guard settings.identity == draft.identity else { throw PersonalDraftFailure.denied }
        guard ReplyStyleContext.validPathId(draft.requestId) else { throw PersonalDraftFailure.invalidReply }
        struct Styled: Decodable, Sendable {
            let requestId: String
            let styledDraft: String
        }
        return try await withDraftAccess { session in
            let before = try await ownedExamples(draft.identity, session)
            try await verifyDraftOwner(draft.identity, session)
            let reply: Styled = try await postDraft(
                draft.identity, session, path: "/api/personal-assist/drafts/\(draft.requestId)/apply-style", body: [:],
                permit: permit
            )
            let after: [String]
            do {
                after = try await ownedExamples(draft.identity, session)
            } catch {
                if Self.endsAccess(error) { throw error }
                throw PersonalDraftFailure.unconfirmed
            }
            guard after == before else {
                try await rejectLostOwner(draft.identity, session)
                throw PersonalDraftFailure.refused("style_changed")
            }
            try await verifyDraftOwner(draft.identity, session)
            guard reply.requestId == draft.requestId, !Self.blank(reply.styledDraft), reply.styledDraft != draft.body else {
                throw PersonalDraftFailure.invalidReply
            }
            return StyledPersonalDraft(body: reply.styledDraft, examples: before)
        }
    }

    package func personalExamples(_ settings: ReplyStyleSettings) async throws -> [String] {
        try await withDraftAccess { session in
            let examples = try await ownedExamples(settings.identity, session)
            try await verifyDraftOwner(settings.identity, session)
            return examples
        }
    }

    private static func blank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func withDraftAccess<T: Sendable>(
        _ operation: (HostRequestContext) async throws -> T
    ) async throws -> T {
        do {
            let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
            return try await profiles.executeIsolated(context: context, operation: operation)
        } catch {
            throw Self.draftCause(error)
        }
    }

    private static func draftCause(_ error: any Error) -> any Error {
        switch error {
        case is PersonalDraftFailure, is CancellationError:
            return error
        case DomainError.noActiveProfile, DomainError.unauthorized, DomainError.serverRefused:
            return PersonalDraftFailure.denied
        default:
            return PersonalDraftFailure.unconfirmed
        }
    }

    private static func endsAccess(_ cause: any Error) -> Bool {
        cause is CancellationError || (cause as? PersonalDraftFailure) == .denied
    }

    private func verifyDraftOwner(_ identity: ReplyStyleContext, _ session: HostRequestContext) async throws {
        try Task.checkCancellation()
        try await profiles.verifyContextActive(session)
        let current: ReplyStyleContext = try await api.get(
            baseURL: session.profile.baseURL, path: "/api/personal-assist/context",
            bearerToken: session.token, classifyPersonalDraft: true
        )
        guard current == identity else { throw PersonalDraftFailure.denied }
        try Task.checkCancellation()
        try await profiles.verifyContextActive(session)
    }

    private func draftExamples(_ identity: ReplyStyleContext, _ session: HostRequestContext) async throws -> [String] {
        try Task.checkCancellation()
        try await profiles.verifyContextActive(session)
        let style: ReplyStyleResponse = try await api.get(
            baseURL: session.profile.baseURL, path: "/api/personal-assist/style",
            queryItems: [URLQueryItem(name: "accountId", value: identity.accountId)],
            bearerToken: session.token, classifyPersonalDraft: true
        )
        guard style.matches(identity) else { throw PersonalDraftFailure.denied }
        return try style.examples.map { example in
            guard let id = example.exampleId else { throw PersonalDraftFailure.invalidReply }
            return id
        }.sorted()
    }

    private func postDraft<Response: Decodable & Sendable>(
        _ identity: ReplyStyleContext, _ session: HostRequestContext, path: String, body: [String: String],
        permit: PersonalSendPermit
    ) async throws -> Response {
        try Task.checkCancellation()
        try permit.claim()
        do {
            return try await api.post(
                baseURL: session.profile.baseURL, path: path, body: body,
                bearerToken: session.token, classifyPersonalDraft: true
            )
        } catch {
            throw try await ownerCheckedCause(error, identity, session)
        }
    }

    private func ownedExamples(_ identity: ReplyStyleContext, _ session: HostRequestContext) async throws -> [String] {
        do {
            return try await draftExamples(identity, session)
        } catch {
            throw try await ownerCheckedCause(error, identity, session)
        }
    }

    private func ownerCheckedCause(
        _ error: any Error, _ identity: ReplyStyleContext, _ session: HostRequestContext
    ) async throws -> any Error {
        let cause = Self.draftCause(error)
        if !Self.endsAccess(cause) { try await rejectLostOwner(identity, session) }
        return cause
    }

    private func rejectLostOwner(_ identity: ReplyStyleContext, _ session: HostRequestContext) async throws {
        do {
            try await verifyDraftOwner(identity, session)
        } catch {
            let cause = Self.draftCause(error)
            if Self.endsAccess(cause) { throw cause }
        }
    }
}
