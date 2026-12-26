@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

@MainActor
final class ProviderFollowUpTests: XCTestCase {
    private func state(
        _ id: String = "host-a",
        url: String = "http://100.64.0.1:4000",
        environment: String? = "env-a"
    ) throws -> ConnectionState {
        let profile = RemoteHostProfile(
            id: id, label: id, baseURL: try XCTUnwrap(URL(string: url)), environmentId: environment
        )
        return ConnectionState(profiles: [profile], activeProfileId: id)
    }

    private func store(_ state: ConnectionState) -> ConnectionStore {
        ConnectionStore(initialState: state, reducer: ConnectionReducer()) { _, _ in }
    }

    func testProviderListIsReadAgainAfterAFailureAndKeptAfterwards() async throws {
        let connection = store(try state())
        let scope = ProviderDirectoryScope(connection.state)
        let model = ProviderDirectoryModel()
        var reads = 0

        await model.load(connection, isActive: true, fetch: {
            reads += 1
            if reads == 1 { throw DomainError.noActiveProfile }
            return testProviders
        }, pause: {})

        XCTAssertEqual(reads, 2)
        XCTAssertEqual(model.directory(for: scope), testProviders)

        await model.load(connection, isActive: true, fetch: {
            throw DomainError.noActiveProfile
        }, pause: { throw CancellationError() })

        XCTAssertEqual(model.directory(for: scope), testProviders)
        let other = ProviderDirectoryScope(try state("host-b", url: "http://100.64.0.2:4000"))
        XCTAssertEqual(model.directory(for: other), ProviderDirectory())
    }

    func testProviderListIsNotReadWhileTheAppIsInactive() async throws {
        let connection = store(try state())
        let model = ProviderDirectoryModel()
        var reads = 0

        await model.load(connection, isActive: false, fetch: {
            reads += 1
            return testProviders
        }, pause: {})

        XCTAssertEqual(reads, 0)
    }

    func testProviderListBelongsToOneAddressEnvironmentAndSession() throws {
        let base = try state()
        var expired = base
        expired.requiresRepair = true

        XCTAssertEqual(ProviderDirectoryScope(base), ProviderDirectoryScope(try state()))
        XCTAssertNotEqual(ProviderDirectoryScope(base), ProviderDirectoryScope(try state(url: "http://100.64.0.9:4000")))
        XCTAssertNotEqual(ProviderDirectoryScope(base), ProviderDirectoryScope(try state(environment: "env-b")))
        XCTAssertNotEqual(ProviderDirectoryScope(base), ProviderDirectoryScope(expired))
    }

    func testExpiredSessionWhileReadingTheProviderListAsksToPairAgain() async throws {
        let connection = store(try state())
        let model = ProviderDirectoryModel()
        var reads = 0

        await model.load(connection, isActive: true, fetch: {
            reads += 1
            throw DomainError.unauthorized
        }, pause: {})

        XCTAssertEqual(reads, 1)
        XCTAssertTrue(connection.state.requiresRepair)
    }

    func testNewChatIsNotSentWhenThePickedAccountCannotBeMatchedWithoutTheList() {
        let viewModel = NewProjectSessionViewModel()
        let selected = [ProviderId("claude"): "c1"]

        XCTAssertNil(
            viewModel.accountOverride(
                defaultProvider: "claude-code", selected: selected, providers: ProviderDirectory()
            )
        )
        XCTAssertEqual(viewModel.sendError, NewChatAccountOverride.unresolvedNotice)
        XCTAssertEqual(
            viewModel.accountOverride(defaultProvider: "claude-code", selected: selected, providers: knownProviders),
            NewChatAccountOverride(provider: "claude-code", accountId: "c1")
        )
        XCTAssertEqual(
            viewModel.accountOverride(defaultProvider: "claude", selected: selected, providers: ProviderDirectory()),
            NewChatAccountOverride(provider: "claude", accountId: "c1")
        )
        XCTAssertEqual(
            viewModel.accountOverride(defaultProvider: "claude-code", selected: [:], providers: ProviderDirectory()),
            NewChatAccountOverride()
        )
        XCTAssertEqual(
            viewModel.accountOverride(
                defaultProvider: "codex", selected: selected, providers: ProviderDirectory(isReceived: true)
            ),
            NewChatAccountOverride()
        )
    }

    func testReviewSettingsResolveAliasesFromTheServerListWithoutRewritingThePolicy() {
        let status = ReviewStatus(
            projectId: "p1",
            units: [
                ReviewUnit(provider: "aurora", usable: true, accountIds: ["a1", "a2"]),
                ReviewUnit(provider: "claude", usable: true, accountIds: ["c1"]),
            ],
            availableModels: ["aurora": [ReviewModelOption(id: "m1")]]
        )
        let stored = ReviewPolicyDraft(
            revision: nil,
            parallel: false,
            maxRounds: 3,
            slots: [ReviewPolicySlot(id: "slot-1", primary: ReviewPolicyCandidate(provider: "aurora-cli", accountId: "a2"))]
        )

        XCTAssertEqual(
            ReviewPolicyLogic.models(for: "aurora-cli", in: status, providers: testProviders).map(\.id), ["m1"]
        )
        let added = ReviewPolicyLogic.addReviewerSlot(to: stored, status: status, accounts: [], providers: testProviders)
        XCTAssertEqual(added.slots.map(\.primary.provider), ["aurora-cli", "claude"])
        let picked = ReviewPolicyLogic.updateSlotPrimary(
            in: stored, at: 0, provider: "aurora", status: status, accounts: [], providers: testProviders
        )
        XCTAssertEqual(picked.slots.first?.primary.accountId, "a2")
        let payload = ReviewPolicyLogic.buildUpdatePayload(projectId: "p1", draft: stored)
        XCTAssertEqual(payload.policy.slots.map(\.primary.provider), ["aurora-cli"])

        XCTAssertTrue(ReviewPolicyLogic.models(for: "aurora-cli", in: status, providers: ProviderDirectory()).isEmpty)
        let unlisted = ReviewPolicyLogic.addReviewerSlot(to: stored, status: status, accounts: [], providers: ProviderDirectory())
        XCTAssertEqual(unlisted.slots.map(\.primary.provider), ["aurora-cli", "aurora"])

        let blocked = ReviewStatus(
            projectId: "p1",
            supportsPolicyConfig: true,
            stackConflict: true,
            units: [ReviewUnit(provider: "aurora", usable: false, accountIds: [])]
        )
        XCTAssertEqual(
            ReviewPolicyLogic.accountBlockers(draft: stored, status: blocked, providers: testProviders),
            ["slot-1 (aurora-cli)"]
        )
        XCTAssertFalse(
            ReviewPolicyLogic.canSaveDraft(
                status: blocked, draft: stored, baseline: stored, canEditWorkspace: true, isSaving: false, providers: testProviders
            )
        )
    }
}
