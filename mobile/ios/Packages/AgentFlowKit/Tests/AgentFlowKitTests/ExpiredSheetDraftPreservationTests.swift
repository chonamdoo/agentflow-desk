import AgentFlowDomain
import Foundation
import XCTest
@testable import AgentFlowFeatures

final class ExpiredSheetDraftPreservationTests: XCTestCase {
    @MainActor
    func testHostDraftScopePreservesDraftOnExpirationAndResetsOnHostSwitchOrRepair() throws {
        let hostA = RemoteHostProfile(id: "host-a", label: "Host A", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")))
        let hostB = RemoteHostProfile(id: "host-b", label: "Host B", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4318")))
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }

        connection.send(.pairingSucceeded(hostA, attemptId: 0))
        let activeScope = HostDraftScope(connection.state)
        let activeDirectory = DirectoryScope(connection.state)

        connection.send(.sessionUnauthorized)
        let expiredScope = HostDraftScope(connection.state)
        let expiredDirectory = DirectoryScope(connection.state)

        XCTAssertTrue(connection.state.requiresRepair)
        XCTAssertTrue(HostDraftScope.preservesDraft(from: activeScope, to: expiredScope))
        XCTAssertNotEqual(activeDirectory, expiredDirectory)

        connection.send(.pairingSucceeded(hostA, attemptId: connection.state.pairingAttemptId))
        let repairedScope = HostDraftScope(connection.state)
        XCTAssertFalse(HostDraftScope.preservesDraft(from: expiredScope, to: repairedScope))

        connection.send(.pairingSucceeded(hostB, attemptId: connection.state.pairingAttemptId))
        let switchedScope = HostDraftScope(connection.state)
        XCTAssertFalse(HostDraftScope.preservesDraft(from: repairedScope, to: switchedScope))

        let disconnected = HostDraftScope(ConnectionState())
        XCTAssertFalse(HostDraftScope.preservesDraft(from: switchedScope, to: disconnected))
    }

    @MainActor
    func testProjectNotesSurviveSessionExpirationAndBlockSaveUntilRecovered() throws {
        let host = RemoteHostProfile(id: "host-a", label: "Host A", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4317")))
        let connection = ConnectionStore(initialState: ConnectionState(), reducer: ConnectionReducer()) { _, _ in }
        connection.send(.pairingSucceeded(host, attemptId: 0))

        let notes = ProjectNotes()
        let activeScope = HostDraftScope(connection.state)
        notes.select(activeScope)
        notes.save("보존할 메모", for: "proj-1", in: activeScope)
        let activeEditor = notes.editor(for: "proj-1", in: activeScope)

        connection.send(.sessionUnauthorized)
        let expiredScope = HostDraftScope(connection.state)
        notes.select(expiredScope)

        XCTAssertEqual(notes.value(for: "proj-1", in: expiredScope), "보존할 메모")
        XCTAssertEqual(notes.editor(for: "proj-1", in: expiredScope), activeEditor)

        let otherHost = RemoteHostProfile(id: "host-b", label: "Host B", baseURL: try XCTUnwrap(URL(string: "http://127.0.0.1:4318")))
        connection.send(.pairingSucceeded(otherHost, attemptId: connection.state.pairingAttemptId))
        let switchedScope = HostDraftScope(connection.state)
        notes.select(switchedScope)

        XCTAssertEqual(notes.value(for: "proj-1", in: switchedScope), "")
        XCTAssertNotEqual(notes.editor(for: "proj-1", in: switchedScope), activeEditor)
    }

    @MainActor
    func testWorkItemSheetSubmitGuardBlocksWhenExpiredOrReadonly() {
        XCTAssertTrue(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: true,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: false,
                isExpired: false,
                isMutating: false,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: true,
                hasRequiredText: true
            )
        )
        XCTAssertFalse(
            SessionWorkItemsSectionView.canSubmitSheetAction(
                canMutate: true,
                isExpired: false,
                isMutating: false,
                hasRequiredText: false
            )
        )
    }

    @MainActor
    func testTranscriptSearchQueryGuardStopsQueriesWhenExpired() {
        XCTAssertTrue(TranscriptSearch.canRunQuery(requiresRepair: false))
        XCTAssertFalse(TranscriptSearch.canRunQuery(requiresRepair: true))
    }

    @MainActor
    func testWorkItemDefaultSheetScopeKeyStaysStableWithoutAuthContextFlags() {
        let keyA = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-a")
        let keyB = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-a")
        let keyOtherHost = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-1", hostId: "host-b")
        let keyOtherSession = SessionWorkItemsSectionView.defaultSheetScopeKey(sessionId: "sess-2", hostId: "host-a")

        XCTAssertEqual(keyA, keyB)
        XCTAssertNotEqual(keyA, keyOtherHost)
        XCTAssertNotEqual(keyA, keyOtherSession)
    }
}
