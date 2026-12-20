@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
#if os(macOS)
import AppKit
#endif
import Foundation
import SwiftUI
import XCTest

private struct SubagentStopRecordingRepo: ProjectRepository {
    let stopHandler: @Sendable (String, String, String) async throws -> SubagentStopStatus
    let detailHandler: @Sendable (String) async throws -> ProjectSessionDetail

    func fetchProjects() async throws -> [ProjectSummary] { [] }
    func createSession(_ input: CreateSessionInput) async throws -> ProjectSessionSummary {
        throw DomainError.invalidInput("unused")
    }
    func fetchIssues(projectId: String) async throws -> [IssueSummary] { [] }
    func resolveOrchestratorSession() async throws -> ProjectSessionSummary {
        throw DomainError.invalidInput("unused")
    }
    func sendOrchestratorPrompt(_ prompt: String, model: ComposerModel?) async throws -> OrchestratorPromptReceipt {
        throw DomainError.invalidInput("unused")
    }
    func fetchSessionDetail(sessionId: String) async throws -> ProjectSessionDetail {
        try await detailHandler(sessionId)
    }
    func sendSessionMessage(sessionId: String, text: String, model: ComposerModel?) async throws -> String {
        "sent"
    }
    func stopSubagent(sessionId: String, itemId: String, controlId: String) async throws -> SubagentStopStatus {
        try await stopHandler(sessionId, itemId, controlId)
    }
}

private final class SubagentStopRecorder: @unchecked Sendable {
    private let lock = NSLock()
    private var calls: [(sessionId: String, itemId: String, controlId: String)] = []
    private var fetchCount = 0

    func recordStop(sessionId: String, itemId: String, controlId: String) {
        lock.withLock {
            calls.append((sessionId, itemId, controlId))
        }
    }

    func recordFetch() {
        lock.withLock {
            fetchCount += 1
        }
    }

    func recordedStops() -> [(sessionId: String, itemId: String, controlId: String)] {
        lock.withLock { calls }
    }

    func recordedFetchCount() -> Int {
        lock.withLock { fetchCount }
    }
}

final class SubagentStopControlTests: XCTestCase {
    private func makeRunningSession(id: String = "sess-parent", status: String = "running") -> ProjectSessionSummary {
        ProjectSessionSummary(
            id: id,
            projectId: "proj-1",
            title: "Parent Session",
            status: status,
            role: "agent",
            provider: "claude",
            model: "claude-sonnet"
        )
    }

    private func makeControllableChild(
        id: String = "item-c1",
        childThreadId: String = "child-1",
        status: SessionSubagentLifecycleStatus = .running,
        controlId: String? = "ctrl-c1",
        controllable: Bool = true
    ) -> SessionObservedSubagent {
        SessionObservedSubagent(
            id: id,
            turnId: "turn-1",
            childThreadId: childThreadId,
            status: status,
            agentType: "research",
            description: "Analyze \(childThreadId)",
            controllable: controllable,
            controlId: controlId
        )
    }

    func testSnapshotParsingExtractsValidControlIdAndFailsClosedOnInvalidOrDuplicateControls() throws {
        let json = """
        {
          "session": {
            "id": "sess-1",
            "projectId": "proj-1",
            "title": "Parent",
            "status": "running",
            "role": "agent",
            "provider": "claude"
          },
          "items": [
            {
              "turnId": "t-1",
              "position": 1,
              "item": {
                "id": "sub-valid",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-valid",
                "agentType": "research",
                "description": "Valid controllable child",
                "controllable": true,
                "controlId": "opaque-token-1"
              }
            },
            {
              "turnId": "t-1",
              "position": 2,
              "item": {
                "id": "sub-false",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-false",
                "controllable": false,
                "controlId": "opaque-token-2"
              }
            },
            {
              "turnId": "t-1",
              "position": 3,
              "item": {
                "id": "sub-legacy",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-legacy",
                "controllable": true,
                "controlSessionId": "legacy-session-id"
              }
            },
            {
              "turnId": "t-1",
              "position": 4,
              "item": {
                "id": "sub-whitespace",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-whitespace",
                "controllable": true,
                "controlId": " padded-token "
              }
            },
            {
              "turnId": "t-1",
              "position": 5,
              "item": {
                "id": "sub-completed",
                "kind": "subagent",
                "status": "completed",
                "childThreadId": "child-completed",
                "controllable": true,
                "controlId": "opaque-token-done"
              }
            },
            {
              "turnId": "t-1",
              "position": 6,
              "item": {
                "id": "sub-self-session",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-self",
                "controllable": true,
                "controlId": "sess-1"
              }
            },
            {
              "turnId": "t-1",
              "position": 7,
              "item": {
                "id": "sub-dup-a",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-dup-a",
                "controllable": true,
                "controlId": "dup-token"
              }
            },
            {
              "turnId": "t-1",
              "position": 8,
              "item": {
                "id": "sub-dup-b",
                "kind": "subagent",
                "status": "in_progress",
                "childThreadId": "child-dup-b",
                "controllable": true,
                "controlId": "dup-token"
              }
            }
          ]
        }
        """

        let dto = try JSONDecoder().decode(SessionDetailResponseDTO.self, from: Data(json.utf8))
        let detail = DtoMapper.mapSessionDetail(dto, fallbackSessionId: "sess-1")
        let byId = Dictionary(uniqueKeysWithValues: detail.observedSubagents.map { ($0.id, $0) })

        XCTAssertEqual(byId["sub-valid"]?.controllable, true)
        XCTAssertEqual(byId["sub-valid"]?.effectiveControlId, "opaque-token-1")

        XCTAssertEqual(byId["sub-false"]?.controllable, false)
        XCTAssertNil(byId["sub-false"]?.effectiveControlId)

        XCTAssertEqual(byId["sub-legacy"]?.controllable, false)
        XCTAssertNil(byId["sub-legacy"]?.effectiveControlId)

        XCTAssertEqual(byId["sub-whitespace"]?.controllable, false)
        XCTAssertNil(byId["sub-whitespace"]?.effectiveControlId)

        XCTAssertEqual(byId["sub-completed"]?.controllable, false)
        XCTAssertNil(byId["sub-completed"]?.effectiveControlId)

        XCTAssertEqual(byId["sub-self-session"]?.controllable, false)
        XCTAssertNil(byId["sub-self-session"]?.effectiveControlId)

        XCTAssertEqual(byId["sub-dup-a"]?.controllable, false)
        XCTAssertNil(byId["sub-dup-a"]?.effectiveControlId)
        XCTAssertEqual(byId["sub-dup-b"]?.controllable, false)
        XCTAssertNil(byId["sub-dup-b"]?.effectiveControlId)
    }

    func testCodableRoundTripStripsControlIdSoItRemainsMemoryOnly() throws {
        let original = makeControllableChild(id: "sub-mem", childThreadId: "child-mem", controlId: "secret-ephemeral-id")
        XCTAssertEqual(original.effectiveControlId, "secret-ephemeral-id")

        let encoded = try JSONEncoder().encode(original)
        let encodedText = try XCTUnwrap(String(data: encoded, encoding: .utf8))
        XCTAssertFalse(encodedText.contains("secret-ephemeral-id"))
        XCTAssertFalse(encodedText.contains("controlId"))
        XCTAssertFalse(encodedText.contains("controllable"))

        let decoded = try JSONDecoder().decode(SessionObservedSubagent.self, from: encoded)
        XCTAssertEqual(decoded.id, original.id)
        XCTAssertEqual(decoded.childThreadId, original.childThreadId)
        XCTAssertFalse(decoded.controllable)
        XCTAssertNil(decoded.controlId)
        XCTAssertNil(decoded.effectiveControlId)
    }

    func testRealtimeFrameParserParsesLiveSubagentControlIdAndClearsOnCompleted() {
        let startedFrame = Data("""
        {"type":"events","events":[
          {"seq":10,"type":"agent.item.started","payload":{
            "sessionId":"sess-live",
            "threadId":"root-1",
            "turnId":"turn-1",
            "item":{
              "id":"item-1",
              "kind":"subagent",
              "status":"in_progress",
              "childThreadId":"child-1",
              "agentType":"research",
              "description":"Live child",
              "controllable":true,
              "controlId":"ws-grant-1"
            }
          }}
        ]}
        """.utf8)
        let completedFrame = Data("""
        {"type":"events","events":[
          {"seq":11,"type":"agent.item.completed","payload":{
            "sessionId":"sess-live",
            "threadId":"root-1",
            "turnId":"turn-1",
            "item":{
              "id":"item-1",
              "kind":"subagent",
              "status":"cancelled",
              "childThreadId":"child-1",
              "agentType":"research",
              "description":"Live child"
            }
          }}
        ]}
        """.utf8)

        let startedEvents = DeskRealtimeFrameParser.parseSessionEvents(from: startedFrame, sessionId: "sess-live")
        XCTAssertEqual(startedEvents.count, 1)
        guard case .subagentUpdated(let sid, let startedChild) = startedEvents[0] else {
            return XCTFail("Expected subagentUpdated event")
        }
        XCTAssertEqual(sid, "sess-live")
        XCTAssertEqual(startedChild.id, "item-1")
        XCTAssertEqual(startedChild.effectiveControlId, "ws-grant-1")

        let completedEvents = DeskRealtimeFrameParser.parseSessionEvents(from: completedFrame, sessionId: "sess-live")
        XCTAssertEqual(completedEvents.count, 2)
        guard case .subagentUpdated(_, let completedChild) = completedEvents[0] else {
            return XCTFail("Expected terminal subagentUpdated event")
        }
        XCTAssertEqual(completedChild.status, .stopped)
        XCTAssertNil(completedChild.effectiveControlId)
        XCTAssertEqual(completedEvents[1], .resync(sessionId: "sess-live"))
    }

    func testReducerClearsControlsOnDisconnectReconnectBackgroundAndConnectionChange() {
        let reducer = ProjectSessionReducer()
        let session = makeRunningSession(id: "sess-1")
        let child = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-1")

        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-1", projectName: "desk", cachedSession: session)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child]), generation: 1)
        ).state
        XCTAssertTrue(state.canStopSubagent(child, sessionScope: .standard))

        let resynced = reducer.reduce(state: state, intent: .realtimeResync).state
        XCTAssertNil(resynced.observedSubagents.first?.effectiveControlId)
        XCTAssertFalse(resynced.expiredSubagentControlIds.contains("ctrl-1"))
        let resyncedLoaded = reducer.reduce(
            state: resynced,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child]), generation: resynced.loadGeneration)
        ).state
        XCTAssertEqual(resyncedLoaded.observedSubagents.first?.effectiveControlId, "ctrl-1")
        XCTAssertTrue(resyncedLoaded.canStopSubagent(child, sessionScope: .standard))

        let backgrounded = reducer.reduce(state: resyncedLoaded, intent: .clearSubagentControls).state
        XCTAssertNil(backgrounded.observedSubagents.first?.effectiveControlId)
        XCTAssertFalse(backgrounded.expiredSubagentControlIds.contains("ctrl-1"))
        let foregrounded = reducer.reduce(
            state: backgrounded,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child]), generation: backgrounded.loadGeneration)
        ).state
        XCTAssertEqual(foregrounded.observedSubagents.first?.effectiveControlId, "ctrl-1")

        let wrongSessionDisconnect = reducer.reduce(
            state: foregrounded,
            intent: .realtimeDisconnected(sessionId: "sess-other")
        ).state
        XCTAssertTrue(wrongSessionDisconnect.isRealtimeConnected)
        XCTAssertEqual(wrongSessionDisconnect.observedSubagents.first?.effectiveControlId, "ctrl-1")

        let disconnected = reducer.reduce(
            state: foregrounded,
            intent: .realtimeDisconnected(sessionId: "sess-1")
        ).state
        XCTAssertFalse(disconnected.isRealtimeConnected)
        XCTAssertNil(disconnected.observedSubagents.first?.effectiveControlId)
        XCTAssertTrue(disconnected.expiredSubagentControlIds.contains("ctrl-1"))
        XCTAssertFalse(disconnected.canStopSubagent(child, sessionScope: .standard))

        let polledWhileDisconnected = reducer.reduce(
            state: disconnected,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child]), generation: disconnected.loadGeneration)
        ).state
        XCTAssertFalse(polledWhileDisconnected.isRealtimeConnected)
        XCTAssertNil(polledWhileDisconnected.observedSubagents.first?.effectiveControlId)

        let wrongSessionUpdate = reducer.reduce(
            state: disconnected,
            intent: .realtimeSubagentUpdated(sessionId: "sess-other", subagent: makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-2"))
        ).state
        XCTAssertFalse(wrongSessionUpdate.isRealtimeConnected)

        let staleResync = reducer.reduce(
            state: disconnected,
            intent: .realtimeSubagentUpdated(sessionId: "sess-1", subagent: child)
        ).state
        XCTAssertNil(staleResync.observedSubagents.first?.effectiveControlId)

        let freshChild = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-2")
        let reconnected = reducer.reduce(
            state: staleResync,
            intent: .realtimeSubagentUpdated(sessionId: "sess-1", subagent: freshChild)
        ).state
        XCTAssertTrue(reconnected.isRealtimeConnected)
        XCTAssertEqual(reconnected.observedSubagents.first?.effectiveControlId, "ctrl-2")
        XCTAssertTrue(reconnected.canStopSubagent(freshChild, sessionScope: .standard))

        let reset = reducer.reduce(state: reconnected, intent: .resetForConnectionChange).state
        XCTAssertTrue(reset.observedSubagents.isEmpty)
        XCTAssertTrue(reset.expiredSubagentControlIds.isEmpty)
    }

    func testReadOnlyAndFailClosedScopesNeverAllowStop() {
        let reducer = ProjectSessionReducer()
        let session = makeRunningSession(id: "sess-ro")
        let child = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-ro")
        var state = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-ro", projectName: "desk", cachedSession: session)
        ).state
        state = reducer.reduce(
            state: state,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child]), generation: 1)
        ).state

        XCTAssertFalse(state.canStopSubagent(child, sessionScope: .readonly))
        XCTAssertFalse(state.canStopSubagent(child, sessionScope: nil))
        XCTAssertFalse(state.canStopSubagent(child, sessionScope: .standard, estopActive: true))
        XCTAssertFalse(state.canStopSubagent(child, sessionScope: .standard, hostMode: .quarantine))
        XCTAssertFalse(state.canStopSubagent(child, sessionScope: .standard, hostMode: .adopting))
        XCTAssertFalse(state.canStopSubagent(child, sessionScope: .standard, connectionAllowsControl: false))

        let roResult = reducer.reduce(state: state, intent: .stopSubagent(itemId: "item-1", sessionScope: .readonly))
        XCTAssertTrue(roResult.effects.isEmpty)
        XCTAssertNil(roResult.state.subagentStopPhases["item-1"])

        let nilScopeResult = reducer.reduce(state: state, intent: .stopSubagent(itemId: "item-1", sessionScope: nil))
        XCTAssertTrue(nilScopeResult.effects.isEmpty)

        let repairResult = reducer.reduce(
            state: state,
            intent: .stopSubagent(itemId: "item-1", sessionScope: .standard, connectionAllowsControl: false)
        )
        XCTAssertTrue(repairResult.effects.isEmpty)
    }

    func testStopOutcomesHandle202RequestedUnknown409And503WithoutAffectingParentOrSiblings() {
        let reducer = ProjectSessionReducer()
        let session = makeRunningSession(id: "sess-2")
        let child1 = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-1")
        let child2 = makeControllableChild(id: "item-2", childThreadId: "child-2", controlId: "ctrl-2")

        var base = reducer.reduce(
            state: ProjectSessionState(),
            intent: .open(sessionId: "sess-2", projectName: "desk", cachedSession: session)
        ).state
        base = reducer.reduce(
            state: base,
            intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child1, child2]), generation: 1)
        ).state

        let stopping = reducer.reduce(state: base, intent: .stopSubagent(itemId: "item-1", sessionScope: .standard))
        XCTAssertEqual(stopping.effects, [.postStopSubagent(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1")])
        XCTAssertEqual(stopping.state.subagentStopPhases["item-1"], .stopping(controlId: "ctrl-1"))
        XCTAssertFalse(stopping.state.isInterrupting)
        XCTAssertTrue(stopping.state.canStopSubagent(child2, sessionScope: .standard))

        let acceptedRequested = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopAccepted(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", status: .requested)
        ).state
        XCTAssertEqual(acceptedRequested.subagentStopPhases["item-1"], .requested)
        XCTAssertEqual(acceptedRequested.observedSubagents.first(where: { $0.id == "item-1" })?.status, .running)
        XCTAssertNil(acceptedRequested.observedSubagents.first(where: { $0.id == "item-1" })?.effectiveControlId)
        XCTAssertEqual(acceptedRequested.observedSubagents.first(where: { $0.id == "item-2" })?.effectiveControlId, "ctrl-2")
        XCTAssertNil(acceptedRequested.errorMessage)

        let acceptedUnknown = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopAccepted(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", status: .unknown)
        ).state
        XCTAssertEqual(acceptedUnknown.subagentStopPhases["item-1"], .unknown)
        XCTAssertEqual(acceptedUnknown.observedSubagents.first(where: { $0.id == "item-1" })?.status, .running)
        XCTAssertFalse(acceptedUnknown.canStopSubagent(child1, sessionScope: .standard))
        XCTAssertTrue(acceptedUnknown.canStopSubagent(child2, sessionScope: .standard))

        let staleResult = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopFailed(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", code: "subagent_stale", message: "stale")
        )
        XCTAssertEqual(staleResult.effects, [.fetchSession(sessionId: "sess-2", generation: 2)])
        XCTAssertNil(staleResult.state.observedSubagents.first(where: { $0.id == "item-1" })?.effectiveControlId)
        XCTAssertEqual(staleResult.state.observedSubagents.first(where: { $0.id == "item-2" })?.effectiveControlId, "ctrl-2")
        XCTAssertNil(staleResult.state.errorMessage)
        if case .notice(let text) = staleResult.state.subagentStopPhases["item-1"] {
            XCTAssertFalse(text.isEmpty)
        } else {
            XCTFail("Expected stale notice on child-1")
        }

        let notControllableResult = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopFailed(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", code: "subagent_not_controllable", message: "unsupported")
        )
        XCTAssertTrue(notControllableResult.effects.isEmpty)
        XCTAssertNil(notControllableResult.state.observedSubagents.first(where: { $0.id == "item-1" })?.effectiveControlId)
        XCTAssertEqual(notControllableResult.state.observedSubagents.first(where: { $0.id == "item-2" })?.effectiveControlId, "ctrl-2")

        let unavailableResult = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopFailed(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", code: "runner_unavailable", message: "offline")
        )
        XCTAssertTrue(unavailableResult.effects.isEmpty)
        XCTAssertEqual(unavailableResult.state.observedSubagents.first(where: { $0.id == "item-1" })?.effectiveControlId, "ctrl-1")
        XCTAssertEqual(unavailableResult.state.observedSubagents.first(where: { $0.id == "item-2" })?.effectiveControlId, "ctrl-2")
        XCTAssertNil(unavailableResult.state.errorMessage)
        if case .notice(let text) = unavailableResult.state.subagentStopPhases["item-1"] {
            XCTAssertTrue(text.contains("실행기"))
        } else {
            XCTFail("Expected runner_unavailable notice")
        }

        let transportDropResult = reducer.reduce(
            state: stopping.state,
            intent: .subagentStopFailed(sessionId: "sess-2", itemId: "item-1", controlId: "ctrl-1", code: nil, message: "timeout")
        )
        XCTAssertEqual(transportDropResult.state.subagentStopPhases["item-1"], .unknown)
        XCTAssertNil(transportDropResult.state.observedSubagents.first(where: { $0.id == "item-1" })?.effectiveControlId)
        XCTAssertEqual(transportDropResult.state.observedSubagents.first(where: { $0.id == "item-2" })?.effectiveControlId, "ctrl-2")
        XCTAssertEqual(transportDropResult.effects, [.fetchSession(sessionId: "sess-2", generation: 2)])
    }

    @MainActor
    private func waitUntil(
        timeoutSeconds: TimeInterval = 2.0,
        condition: @MainActor () -> Bool
    ) async {
        let deadline = Date().addingTimeInterval(timeoutSeconds)
        while !condition(), Date() < deadline {
            await Task.yield()
            try? await Task.sleep(for: .milliseconds(5))
        }
    }

    @MainActor
    func testStoreWiresPostStopSubagentEffectToRepositoryAndHandlesErrors() async throws {
        let recorder = SubagentStopRecorder()
        let session = makeRunningSession(id: "sess-store")
        let child = makeControllableChild(id: "item-store", childThreadId: "child-store", controlId: "ctrl-store")
        let repo = SubagentStopRecordingRepo(
            stopHandler: { sid, iid, cid in
                recorder.recordStop(sessionId: sid, itemId: iid, controlId: cid)
                return .requested
            },
            detailHandler: { _ in
                recorder.recordFetch()
                return ProjectSessionDetail(session: session, observedSubagents: [child])
            }
        )
        let store = AppStores.makeProjectSessionStore(projectRepo: repo)
        store.send(.open(sessionId: "sess-store", projectName: "desk", cachedSession: session))
        await waitUntil { store.state.observedSubagents.first?.effectiveControlId == "ctrl-store" }
        XCTAssertEqual(store.state.observedSubagents.first?.effectiveControlId, "ctrl-store")

        store.send(.stopSubagent(itemId: "item-store", sessionScope: .standard))
        await waitUntil { store.state.subagentStopPhases["item-store"] == .requested }
        let stops = recorder.recordedStops()
        XCTAssertEqual(stops.count, 1)
        XCTAssertEqual(stops.first?.sessionId, "sess-store")
        XCTAssertEqual(stops.first?.itemId, "item-store")
        XCTAssertEqual(stops.first?.controlId, "ctrl-store")
        XCTAssertEqual(store.state.subagentStopPhases["item-store"], .requested)
    }

    #if os(macOS)
    @MainActor
    func testSessionProgressObservationCardRendersStopControlOnlyWhenEligible() {
        let controllableChild = makeControllableChild(id: "item-1", childThreadId: "child-live", controlId: "ctrl-1")
        let observedOnlyChild = makeControllableChild(id: "item-2", childThreadId: "child-obs", controlId: nil, controllable: false)
        let doneChild = makeControllableChild(id: "item-3", childThreadId: "child-done", status: .completed, controlId: nil, controllable: false)

        let writableState = ProjectSessionState(
            sessionId: "sess-ui",
            session: makeRunningSession(id: "sess-ui"),
            observedSubagents: [controllableChild, observedOnlyChild, doneChild],
            isRealtimeConnected: true
        )

        var evaluatedWritable: [String: Bool] = [:]
        let writableCard = SessionProgressObservationCard(
            reportedTodoLists: [],
            observedSubagents: writableState.observedSubagents,
            subagentStopPhases: writableState.subagentStopPhases,
            canStopSubagent: { child in
                let allowed = writableState.canStopSubagent(child, sessionScope: .standard)
                evaluatedWritable[child.id] = allowed
                return allowed
            },
            onStopSubagent: { _ in }
        )
        let writableHost = NSHostingController(rootView: writableCard.frame(width: 390))
        let writableSize = writableHost.sizeThatFits(in: CGSize(width: 390, height: 1800))

        var evaluatedReadonly: [String: Bool] = [:]
        let readonlyCard = SessionProgressObservationCard(
            reportedTodoLists: [],
            observedSubagents: writableState.observedSubagents,
            subagentStopPhases: writableState.subagentStopPhases,
            canStopSubagent: { child in
                let allowed = writableState.canStopSubagent(child, sessionScope: .readonly)
                evaluatedReadonly[child.id] = allowed
                return allowed
            },
            onStopSubagent: { _ in }
        )
        let readonlyHost = NSHostingController(rootView: readonlyCard.frame(width: 390))
        let readonlySize = readonlyHost.sizeThatFits(in: CGSize(width: 390, height: 1800))

        XCTAssertEqual(evaluatedWritable["item-1"], true)
        XCTAssertEqual(evaluatedWritable["item-2"], false)
        XCTAssertEqual(evaluatedWritable["item-3"], false)
        XCTAssertEqual(evaluatedReadonly["item-1"], false)
        XCTAssertEqual(evaluatedReadonly["item-2"], false)
        XCTAssertEqual(evaluatedReadonly["item-3"], false)
        XCTAssertGreaterThan(writableSize.height, readonlySize.height)
        XCTAssertLessThanOrEqual(writableSize.width, 390.5)
        XCTAssertLessThanOrEqual(readonlySize.width, 390.5)
    }
    #endif

    @MainActor
    func testScenePhaseBackgroundClearsControlsAndRealtimeEventsUpdateStore() async throws {
        let session = makeRunningSession(id: "sess-scene")
        let child = makeControllableChild(id: "item-scene", childThreadId: "child-scene", controlId: "ctrl-scene")
        let repo = SubagentStopRecordingRepo(
            stopHandler: { _, _, _ in .requested },
            detailHandler: { _ in ProjectSessionDetail(session: session, observedSubagents: [child]) }
        )
        let store = AppStores.makeProjectSessionStore(projectRepo: repo)
        store.send(.open(sessionId: "sess-scene", projectName: "desk", cachedSession: session))
        await waitUntil { store.state.observedSubagents.first?.effectiveControlId == "ctrl-scene" }
        XCTAssertEqual(store.state.observedSubagents.first?.effectiveControlId, "ctrl-scene")

        ProjectSessionView.handleScenePhaseChange(from: .active, to: .background, store: store)
        XCTAssertNil(store.state.observedSubagents.first?.effectiveControlId)

        let liveUpdated = makeControllableChild(id: "item-scene", childThreadId: "child-scene", controlId: "ctrl-scene-2")
        ProjectSessionView.handleRealtimeEvent(.subagentUpdated(sessionId: "sess-scene", subagent: liveUpdated), store: store)
        XCTAssertEqual(store.state.observedSubagents.first?.effectiveControlId, "ctrl-scene-2")

        ProjectSessionView.handleRealtimeEvent(.disconnected(sessionId: "sess-scene"), store: store)
        XCTAssertFalse(store.state.isRealtimeConnected)
        XCTAssertNil(store.state.observedSubagents.first?.effectiveControlId)
    }
}
