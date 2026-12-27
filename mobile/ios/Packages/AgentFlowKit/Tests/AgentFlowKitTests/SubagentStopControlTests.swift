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
        XCTAssertEqual(completedEvents[1], .changed(sessionId: "sess-live"))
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

    private actor TestGate {
        private var open = false
        private var waiters: [CheckedContinuation<Void, Never>] = []

        func release() {
            open = true
            let pending = waiters
            waiters.removeAll()
            for waiter in pending {
                waiter.resume()
            }
        }

        func wait() async {
            if open { return }
            await withCheckedContinuation { continuation in
                if open {
                    continuation.resume()
                } else {
                    waiters.append(continuation)
                }
            }
        }
    }

    private final class ConnectionIdTestSocket: DeskWebSocketConnection, @unchecked Sendable {
        enum Step: Sendable {
            case receive(String)
            case wait(TestGate)
            case fail(URLError.Code)
            case suspendUntilCancelled
        }

        private let lock = NSLock()
        private var steps: [Step]
        private var cancelled = false
        private var cancelWaiter: CheckedContinuation<Void, Never>?
        let closeCodeRawValue: Int
        let httpStatusCode: Int?

        init(
            steps: [Step],
            closeCodeRawValue: Int = URLSessionWebSocketTask.CloseCode.invalid.rawValue,
            httpStatusCode: Int? = nil
        ) {
            self.steps = steps
            self.closeCodeRawValue = closeCodeRawValue
            self.httpStatusCode = httpStatusCode
        }

        func resume() {}

        func receive() async throws -> URLSessionWebSocketTask.Message {
            while true {
                let (next, isCancelled) = lock.withLock {
                    (steps.isEmpty ? nil : steps.removeFirst(), cancelled)
                }
                if isCancelled {
                    throw URLError(.cancelled)
                }
                switch next {
                case .receive(let text):
                    return .string(text)
                case .wait(let gate):
                    await gate.wait()
                    continue
                case .fail(let code):
                    throw URLError(code)
                case .suspendUntilCancelled, nil:
                    await withTaskCancellationHandler {
                        await withCheckedContinuation { continuation in
                            let alreadyCancelled = lock.withLock { () -> Bool in
                                if cancelled || Task.isCancelled { return true }
                                cancelWaiter = continuation
                                return false
                            }
                            if alreadyCancelled {
                                continuation.resume()
                            }
                        }
                    } onCancel: {
                        self.cancel(with: .goingAway, reason: nil)
                    }
                    throw URLError(.cancelled)
                }
            }
        }

        func send(_ message: URLSessionWebSocketTask.Message) async throws {}

        func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
            let waiter = lock.withLock { () -> CheckedContinuation<Void, Never>? in
                cancelled = true
                let w = cancelWaiter
                cancelWaiter = nil
                return w
            }
            waiter?.resume()
        }
    }

    private final class ConnectionIdTestTokenStore: SecureTokenStore, @unchecked Sendable {
        private let lock = NSLock()
        private var tokens: [String: String] = [:]

        func saveToken(_ token: String, forKey key: String) throws {
            lock.withLock { tokens[key] = token }
        }

        func loadToken(forKey key: String) -> String? {
            lock.withLock { tokens[key] }
        }

        func deleteToken(forKey key: String) {
            lock.withLock { _ = tokens.removeValue(forKey: key) }
        }
    }

    private struct ConnectionIdStubSigner: BiometricSigner {
        func createKeyIfNeeded() throws -> String { "stub-key" }
        func existingPublicKey() -> String? { "stub-key" }
        func sign(payload: String, reason: String) async -> Result<String, DomainError> { .success("stub-sig") }
    }

    private struct EmptyJsonResponse: Decodable, Sendable {}

    private final class ConnectionIdCaptureURLProtocol: URLProtocol {
        private static let lock = NSLock()
        nonisolated(unsafe) private static var handler: (@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))?
        nonisolated(unsafe) private static var capturedRequests: [URLRequest] = []
        nonisolated(unsafe) private static var capturedBodies: [Data?] = []

        static func reset(handler: @escaping @Sendable (URLRequest) throws -> (HTTPURLResponse, Data)) {
            lock.withLock {
                self.handler = handler
                self.capturedRequests = []
                self.capturedBodies = []
            }
        }

        static func snapshot() -> [(request: URLRequest, body: Data?)] {
            lock.withLock {
                zip(capturedRequests, capturedBodies).map { ($0, $1) }
            }
        }

        override class func canInit(with request: URLRequest) -> Bool { true }
        override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

        override func startLoading() {
            let bodyData: Data?
            if let direct = request.httpBody {
                bodyData = direct
            } else if let stream = request.httpBodyStream {
                stream.open()
                defer { stream.close() }
                var data = Data()
                var buffer = [UInt8](repeating: 0, count: 4096)
                while stream.hasBytesAvailable {
                    let read = stream.read(&buffer, maxLength: buffer.count)
                    if read > 0 {
                        data.append(buffer, count: read)
                    } else {
                        break
                    }
                }
                bodyData = data.isEmpty ? nil : data
            } else {
                bodyData = nil
            }

            let activeHandler = Self.lock.withLock { () -> (@Sendable (URLRequest) throws -> (HTTPURLResponse, Data))? in
                Self.capturedRequests.append(request)
                Self.capturedBodies.append(bodyData)
                return Self.handler
            }

            do {
                guard let activeHandler else {
                    throw URLError(.badServerResponse)
                }
                let (response, data) = try activeHandler(request)
                client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
                client?.urlProtocol(self, didLoad: data)
                client?.urlProtocolDidFinishLoading(self)
            } catch {
                client?.urlProtocol(self, didFailWithError: error)
            }
        }

        override func stopLoading() {}
    }

    private func makeCapturedURLSession() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ConnectionIdCaptureURLProtocol.self]
        return URLSession(configuration: config)
    }

    func testHelloFrameParsingExtractsValidConnectionIdAndFailsClosedOnMissingOrInvalid() {
        let valid = Data(#"{"type":"hello","protocolVersion":1,"serverVersion":"0.1.0","seq":42,"connectionId":"wsc_0123456789abcdef0123456789abcdef"}"#.utf8)
        let parsedValid = DeskRealtimeFrameParser.helloFrame(from: valid)
        XCTAssertEqual(parsedValid?.seq, 42)
        XCTAssertEqual(parsedValid?.connectionId, "wsc_0123456789abcdef0123456789abcdef")

        let omitted = Data(#"{"type":"hello","protocolVersion":1,"serverVersion":"0.1.0","seq":43}"#.utf8)
        let parsedOmitted = DeskRealtimeFrameParser.helloFrame(from: omitted)
        XCTAssertEqual(parsedOmitted?.seq, 43)
        XCTAssertNil(parsedOmitted?.connectionId)

        let invalidPayloads = [
            #"{"type":"hello","protocolVersion":1,"seq":44,"connectionId":""}"#,
            #"{"type":"hello","protocolVersion":1,"seq":44,"connectionId":" wsc_0123456789abcdef0123456789abcdef "}"#,
            #"{"type":"hello","protocolVersion":1,"seq":44,"connectionId":"wsc_bad space"}"#,
            #"{"type":"hello","protocolVersion":1,"seq":44,"connectionId":"wsc_bad\r\nHeader: 1"}"#,
            #"{"type":"hello","protocolVersion":1,"seq":44,"connectionId":"wsc_한글"}"#
        ]
        for raw in invalidPayloads {
            let parsed = DeskRealtimeFrameParser.helloFrame(from: Data(raw.utf8))
            XCTAssertEqual(parsed?.seq, 44)
            XCTAssertNil(parsed?.connectionId)
        }
    }

    func testRealtimeConnectionIdStoreIsMemoryOnlyAndOriginScoped() throws {
        let storeA = RealtimeConnectionIdStore()
        let storeB = RealtimeConnectionIdStore()
        let hostA = try XCTUnwrap(URL(string: "https://desk-a.tail.ts.net"))
        let hostB = try XCTUnwrap(URL(string: "https://desk-b.tail.ts.net"))
        let owner1 = UUID()
        let owner2 = UUID()

        let stored = storeA.set("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", baseURL: hostA, owner: owner1)
        XCTAssertEqual(stored, "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        XCTAssertEqual(storeA.connectionId(for: hostA), "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        XCTAssertNil(storeA.connectionId(for: hostB))
        XCTAssertNil(storeB.connectionId(for: hostA))

        let defaultsDump = UserDefaults.standard.dictionaryRepresentation().values.map { "\($0)" }.joined(separator: " ")
        XCTAssertFalse(defaultsDump.contains("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"))

        storeA.clear(owner: owner2)
        XCTAssertEqual(storeA.connectionId(for: hostA), "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")

        storeA.set("wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", baseURL: hostA, owner: owner2)
        XCTAssertEqual(storeA.connectionId(for: hostA), "wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")

        storeA.clear(owner: owner2)
        XCTAssertEqual(storeA.connectionId(for: hostA), "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")

        storeA.clear(owner: owner1)
        XCTAssertNil(storeA.connectionId(for: hostA))
    }

    func testApiClientAttachesConnectionIdOnSessionGetsAndStopAndClearsOn401And403() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-hdr.tail.ts.net"))
        let otherHost = try XCTUnwrap(URL(string: "https://other.tail.ts.net"))
        let connectionIdStore = RealtimeConnectionIdStore()
        let owner = UUID()
        let connId = "wsc_11112222333344445555666677778888"
        connectionIdStore.set(connId, baseURL: baseURL, owner: owner)

        ConnectionIdCaptureURLProtocol.reset { request in
            let url = try XCTUnwrap(request.url)
            let path = url.path
            if path.hasSuffix("/subagents/stop") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 202, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"status":"requested"}"#.utf8))
            }
            if path.hasSuffix("/gh-401") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 401, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"error":{"code":"gh_unauthenticated","message":"gh login required"}}"#.utf8))
            }
            if path.hasSuffix("/auth-401") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 401, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"error":{"code":"unauthorized","message":"expired"}}"#.utf8))
            }
            if path.hasSuffix("/sessions/sess-403") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"error":{"code":"forbidden","message":"archived session"}}"#.utf8))
            }
            if path.hasSuffix("/projects/other-403") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"error":{"code":"forbidden","message":"project scope"}}"#.utf8))
            }
            if path.hasSuffix("/readonly-403") {
                let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 403, httpVersion: nil, headerFields: nil))
                return (response, Data(#"{"error":{"code":"readonly_forbidden","message":"readonly"}}"#.utf8))
            }
            let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil))
            return (response, Data(#"{"session":{"id":"sess-1","status":"running"},"items":[]}"#.utf8))
        }

        let apiClient = AgentFlowAPIClient(session: makeCapturedURLSession(), connectionIdStore: connectionIdStore)
        let tokenStore = ConnectionIdTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(id: "p-hdr", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(profile, bearerToken: "cds_tok")
        _ = try await profileStore.selectProfile(id: profile.id)
        connectionIdStore.set(connId, baseURL: baseURL, owner: owner)

        let repo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: ConnectionIdStubSigner())

        _ = try await repo.fetchSessionDetail(sessionId: "sess-1")
        let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/sessions/sess-1/snapshot", bearerToken: "cds_tok")
        let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/sessions/sess-1/threads/th-1/items", bearerToken: "cds_tok")
        let stopStatus = try await repo.stopSubagent(sessionId: "sess-1", itemId: "item-1", controlId: "ctrl-1")
        XCTAssertEqual(stopStatus, .requested)

        let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/sessions/sess-1", bearerToken: nil)
        let _: EmptyJsonResponse = try await apiClient.get(baseURL: otherHost, path: "/api/sessions/sess-1", bearerToken: "cds_tok")
        let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/.well-known/afdesk/environment", bearerToken: "cds_tok")

        let captured = ConnectionIdCaptureURLProtocol.snapshot()
        XCTAssertEqual(captured.count, 7)
        XCTAssertEqual(captured[0].request.value(forHTTPHeaderField: "X-AF-Connection-Id"), connId)
        XCTAssertEqual(captured[1].request.value(forHTTPHeaderField: "X-AF-Connection-Id"), connId)
        XCTAssertEqual(captured[2].request.value(forHTTPHeaderField: "X-AF-Connection-Id"), connId)
        XCTAssertEqual(captured[3].request.value(forHTTPHeaderField: "X-AF-Connection-Id"), connId)

        let stopBodyData = try XCTUnwrap(captured[3].body)
        let stopBodyObj = try XCTUnwrap(JSONSerialization.jsonObject(with: stopBodyData) as? [String: String])
        XCTAssertEqual(stopBodyObj, ["itemId": "item-1", "controlId": "ctrl-1"])

        XCTAssertNil(captured[4].request.value(forHTTPHeaderField: "X-AF-Connection-Id"))
        XCTAssertNil(captured[5].request.value(forHTTPHeaderField: "X-AF-Connection-Id"))
        XCTAssertNil(captured[6].request.value(forHTTPHeaderField: "X-AF-Connection-Id"))

        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: otherHost, path: "/api/auth-401", bearerToken: "cds_tok")
            XCTFail("Expected other-host 401")
        } catch DomainError.unauthorized {}
        XCTAssertEqual(connectionIdStore.connectionId(for: baseURL), connId)

        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/projects/other-403", bearerToken: "cds_tok")
            XCTFail("Expected unrelated 403")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "forbidden")
        }
        XCTAssertEqual(connectionIdStore.connectionId(for: baseURL), connId)

        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/gh-401", bearerToken: "cds_tok")
            XCTFail("Expected non-session 401")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "gh_unauthenticated")
        }
        XCTAssertEqual(connectionIdStore.connectionId(for: baseURL), connId)

        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/sessions/sess-403", bearerToken: "cds_tok")
            XCTFail("Expected resource-level session 403")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "forbidden")
        }
        XCTAssertEqual(connectionIdStore.connectionId(for: baseURL), connId)

        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/auth-401", bearerToken: "cds_tok")
            XCTFail("Expected 401")
        } catch DomainError.unauthorized {}
        XCTAssertNil(connectionIdStore.currentConnectionId)

        connectionIdStore.set(connId, baseURL: baseURL, owner: owner)
        do {
            let _: EmptyJsonResponse = try await apiClient.get(baseURL: baseURL, path: "/api/readonly-403", bearerToken: "cds_tok")
            XCTFail("Expected readonly 403")
        } catch DomainError.serverRefused(let code, _) {
            XCTAssertEqual(code, "readonly_forbidden")
        }
        XCTAssertNil(connectionIdStore.currentConnectionId)
    }

    @MainActor
    func testHostSwitchAndBackgroundClearConnectionIdAlongsideControls() async throws {
        let hostA = try XCTUnwrap(URL(string: "https://desk-switch-a.tail.ts.net"))
        let hostB = try XCTUnwrap(URL(string: "https://desk-switch-b.tail.ts.net"))
        let connectionIdStore = RealtimeConnectionIdStore()
        let apiClient = AgentFlowAPIClient(connectionIdStore: connectionIdStore)
        let tokenStore = ConnectionIdTestTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profileA = RemoteHostProfile(id: "host-a", label: "A", baseURL: hostA, scope: .standard)
        let profileB = RemoteHostProfile(id: "host-b", label: "B", baseURL: hostB, scope: .standard)
        try await profileStore.saveProfile(profileA, bearerToken: "cds_a")
        try await profileStore.saveProfile(profileB, bearerToken: "cds_b")
        _ = try await profileStore.selectProfile(id: profileA.id)

        let owner = UUID()
        connectionIdStore.set("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", baseURL: hostA, owner: owner)
        XCTAssertEqual(connectionIdStore.connectionId(for: hostA), "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")

        _ = try await profileStore.selectProfile(id: profileB.id)
        XCTAssertNil(connectionIdStore.currentConnectionId)

        connectionIdStore.set("wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb", baseURL: hostB, owner: owner)
        let session = makeRunningSession(id: "sess-bg")
        let child = makeControllableChild(id: "item-bg", childThreadId: "child-bg", controlId: "ctrl-bg")
        let repo = SubagentStopRecordingRepo(
            stopHandler: { _, _, _ in .requested },
            detailHandler: { _ in ProjectSessionDetail(session: session, observedSubagents: [child]) }
        )
        let store = await MainActor.run {
            AppStores.makeProjectSessionStore(
                projectRepo: repo,
                onClearRealtimeConnectionId: { connectionIdStore.clearAll() }
            )
        }
        await MainActor.run {
            store.send(.open(sessionId: "sess-bg", projectName: "desk", cachedSession: session))
        }
        await waitUntil { store.state.observedSubagents.first?.effectiveControlId == "ctrl-bg" }
        XCTAssertEqual(connectionIdStore.currentConnectionId, "wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")

        await MainActor.run {
            ProjectSessionView.handleScenePhaseChange(from: .active, to: .background, store: store)
        }
        XCTAssertNil(connectionIdStore.currentConnectionId)
        let controlAfterBg = await MainActor.run { store.state.observedSubagents.first?.effectiveControlId }
        XCTAssertNil(controlAfterBg)
    }

    func testStreamSessionEventsStoresConnectionIdRefetchesOnNewHelloAndClearsOnDisconnectAndReadonly() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-ws-conn.tail.ts.net"))
        let connectionIdStore = RealtimeConnectionIdStore()
        let tokenStore = ConnectionIdTestTokenStore()
        let profileStore = RemoteProfileStore(
            tokenStore: tokenStore,
            apiClient: AgentFlowAPIClient(connectionIdStore: connectionIdStore)
        )
        let stdProfile = RemoteHostProfile(id: "std-ws", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(stdProfile, bearerToken: "cds_ws")
        _ = try await profileStore.selectProfile(id: stdProfile.id)

        let disconnectGate = TestGate()
        let reconnectGate = TestGate()
        let socket1 = ConnectionIdTestSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":10,"connectionId":"wsc_11111111111111111111111111111111"}"#),
            .wait(disconnectGate),
            .fail(.networkConnectionLost)
        ])
        let socket2 = ConnectionIdTestSocket(steps: [
            .wait(reconnectGate),
            .receive(#"{"type":"hello","protocolVersion":1,"seq":11,"connectionId":"wsc_22222222222222222222222222222222"}"#),
            .suspendUntilCancelled
        ])

        final class SocketQueue: @unchecked Sendable {
            private let lock = NSLock()
            private var sockets: [ConnectionIdTestSocket]
            init(_ sockets: [ConnectionIdTestSocket]) { self.sockets = sockets }
            func next() -> ConnectionIdTestSocket {
                lock.withLock {
                    if !sockets.isEmpty { return sockets.removeFirst() }
                    return ConnectionIdTestSocket(steps: [.suspendUntilCancelled])
                }
            }
        }

        let queue = SocketQueue([socket1, socket2])
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in queue.next() },
            retrySleep: { _ in },
            connectionIdStore: connectionIdStore
        )

        var seen: [(event: DeskSessionEvent, connId: String?)] = []
        for await event in client.streamSessionEvents(sessionId: "sess-ws") {
            seen.append((event, connectionIdStore.connectionId(for: baseURL)))
            if seen.count == 1 {
                await disconnectGate.release()
            } else if seen.count == 2 {
                await reconnectGate.release()
            } else if seen.count == 3 {
                break
            }
        }

        XCTAssertEqual(seen.count, 3)
        XCTAssertEqual(seen[0].event, .resync(sessionId: "sess-ws"))
        XCTAssertEqual(seen[0].connId, "wsc_11111111111111111111111111111111")
        XCTAssertEqual(seen[1].event, .disconnected(sessionId: "sess-ws"))
        XCTAssertNil(seen[1].connId)
        XCTAssertEqual(seen[2].event, .resync(sessionId: "sess-ws"))
        XCTAssertEqual(seen[2].connId, "wsc_22222222222222222222222222222222")

        XCTAssertNil(connectionIdStore.connectionId(for: baseURL))

        let roProfile = RemoteHostProfile(id: "ro-ws", label: "ReadOnly", baseURL: baseURL, scope: .readonly)
        try await profileStore.saveProfile(roProfile, bearerToken: "cds_ro")
        _ = try await profileStore.selectProfile(id: roProfile.id)

        let roSocket = ConnectionIdTestSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":20}"#),
            .receive(#"{"type":"events","events":[{"seq":21,"type":"agent.turn.progress","payload":{"sessionId":"sess-ro","turnId":"t-1","label":"working"}}]}"#),
            .suspendUntilCancelled
        ])
        let roClient = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in roSocket },
            retrySleep: { _ in },
            connectionIdStore: connectionIdStore
        )

        var roEvents: [DeskSessionEvent] = []
        for await event in roClient.streamSessionEvents(sessionId: "sess-ro") {
            roEvents.append(event)
            if roEvents.count == 1 {
                break
            }
        }
        XCTAssertEqual(roEvents, [.progress(sessionId: "sess-ro", turnId: "t-1", label: "working")])
        XCTAssertNil(connectionIdStore.currentConnectionId)
    }

    func testStreamSessionEventsStopsAndNotifiesUnauthorizedOn4001And401() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-ws-unauth.tail.ts.net"))
        for scenario in [(code: 4001, http: nil as Int?), (code: URLSessionWebSocketTask.CloseCode.invalid.rawValue, http: 401)] {
            let connectionIdStore = RealtimeConnectionIdStore()
            let tokenStore = ConnectionIdTestTokenStore()
            let profileStore = RemoteProfileStore(
                tokenStore: tokenStore,
                apiClient: AgentFlowAPIClient(connectionIdStore: connectionIdStore)
            )
            let profile = RemoteHostProfile(id: "host-ws-\(scenario.code)", label: "Desk", baseURL: baseURL, scope: .standard)
            try await profileStore.saveProfile(profile, bearerToken: "cds_ws")
            _ = try await profileStore.selectProfile(id: profile.id)
            connectionIdStore.set("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", baseURL: baseURL, owner: UUID())

            final class Recorder: @unchecked Sendable {
                private let lock = NSLock()
                var socketCount = 0
                var unauthorizedIds: [String] = []
                func recordSocket() -> Int { lock.withLock { socketCount += 1; return socketCount } }
                func recordUnauthorized(_ id: String) { lock.withLock { unauthorizedIds.append(id) } }
            }
            let recorder = Recorder()
            let client = LiveDeskRoomRealtimeClient(
                profileStore: profileStore,
                webSocketFactory: { _ in
                    _ = recorder.recordSocket()
                    return ConnectionIdTestSocket(
                        steps: [.fail(.networkConnectionLost)],
                        closeCodeRawValue: scenario.code,
                        httpStatusCode: scenario.http
                    )
                },
                retrySleep: { _ in },
                connectionIdStore: connectionIdStore,
                onUnauthorized: { recorder.recordUnauthorized($0) }
            )

            for await _ in client.streamSessionEvents(sessionId: "sess-1") {}
            XCTAssertEqual(recorder.socketCount, 1)
            XCTAssertEqual(recorder.unauthorizedIds, [profile.id])
            XCTAssertNil(connectionIdStore.connectionId(for: baseURL))
        }

        let connectionIdStore = RealtimeConnectionIdStore()
        let tokenStore = ConnectionIdTestTokenStore()
        let profileStore = RemoteProfileStore(
            tokenStore: tokenStore,
            apiClient: AgentFlowAPIClient(connectionIdStore: connectionIdStore)
        )
        let profile = RemoteHostProfile(id: "host-ws-retry", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(profile, bearerToken: "cds_ws")
        _ = try await profileStore.selectProfile(id: profile.id)

        final class RetryRecorder: @unchecked Sendable {
            private let lock = NSLock()
            var socketCount = 0
            var unauthorizedIds: [String] = []
            func nextSocket() -> ConnectionIdTestSocket {
                let index = lock.withLock { socketCount += 1; return socketCount }
                if index == 1 {
                    return ConnectionIdTestSocket(steps: [.fail(.networkConnectionLost)])
                }
                return ConnectionIdTestSocket(steps: [
                    .receive(#"{"type":"hello","protocolVersion":1,"seq":5}"#),
                    .suspendUntilCancelled
                ])
            }
            func recordUnauthorized(_ id: String) { lock.withLock { unauthorizedIds.append(id) } }
        }
        let retryRecorder = RetryRecorder()
        let retryClient = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in retryRecorder.nextSocket() },
            retrySleep: { _ in },
            connectionIdStore: connectionIdStore,
            onUnauthorized: { retryRecorder.recordUnauthorized($0) }
        )

        var seen: [DeskSessionEvent] = []
        for await event in retryClient.streamSessionEvents(sessionId: "sess-retry") {
            seen.append(event)
            if seen.count == 2 { break }
        }
        XCTAssertEqual(retryRecorder.socketCount, 2)
        XCTAssertTrue(retryRecorder.unauthorizedIds.isEmpty)
        XCTAssertEqual(seen, [.disconnected(sessionId: "sess-retry"), .resync(sessionId: "sess-retry")])
    }

    func testStreamSessionEventsReconnectsWithReplacedTokenWhenStaleSocketClosesWith4001Or401() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-ws-rotate.tail.ts.net"))
        for scenario in [(code: 4001, http: nil as Int?), (code: URLSessionWebSocketTask.CloseCode.invalid.rawValue, http: 401)] {
            let connectionIdStore = RealtimeConnectionIdStore()
            let tokenStore = ConnectionIdTestTokenStore()
            let profileStore = RemoteProfileStore(
                tokenStore: tokenStore,
                apiClient: AgentFlowAPIClient(connectionIdStore: connectionIdStore)
            )
            let profile = RemoteHostProfile(id: "host-rotate-\(scenario.code)", label: "Desk", baseURL: baseURL, scope: .standard)
            try await profileStore.saveProfile(profile, bearerToken: "cds_old")
            _ = try await profileStore.selectProfile(id: profile.id)

            let socket1Created = TestGate()
            let allowStaleClose = TestGate()
            final class RotateRecorder: @unchecked Sendable {
                private let lock = NSLock()
                var authHeaders: [String?] = []
                var unauthorizedIds: [String] = []
                var connIdOnSecondSocket: String?
                func nextSocket(
                    request: URLRequest,
                    code: Int,
                    http: Int?,
                    socket1Created: TestGate,
                    allowStaleClose: TestGate,
                    connectionIdStore: RealtimeConnectionIdStore,
                    baseURL: URL
                ) -> ConnectionIdTestSocket {
                    let index = lock.withLock { () -> Int in
                        authHeaders.append(request.value(forHTTPHeaderField: "Authorization"))
                        return authHeaders.count
                    }
                    if index == 1 {
                        Task { await socket1Created.release() }
                        return ConnectionIdTestSocket(
                            steps: [.wait(allowStaleClose), .fail(.networkConnectionLost)],
                            closeCodeRawValue: code,
                            httpStatusCode: http
                        )
                    }
                    lock.withLock {
                        connIdOnSecondSocket = connectionIdStore.connectionId(for: baseURL)
                    }
                    return ConnectionIdTestSocket(steps: [
                        .receive(#"{"type":"hello","protocolVersion":1,"seq":7,"connectionId":"wsc_bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#),
                        .suspendUntilCancelled
                    ])
                }
                func recordUnauthorized(_ id: String) { lock.withLock { unauthorizedIds.append(id) } }
                func snapshot() -> ([String?], [String], String?) {
                    lock.withLock { (authHeaders, unauthorizedIds, connIdOnSecondSocket) }
                }
            }

            let recorder = RotateRecorder()
            let client = LiveDeskRoomRealtimeClient(
                profileStore: profileStore,
                webSocketFactory: { request in
                    recorder.nextSocket(
                        request: request,
                        code: scenario.code,
                        http: scenario.http,
                        socket1Created: socket1Created,
                        allowStaleClose: allowStaleClose,
                        connectionIdStore: connectionIdStore,
                        baseURL: baseURL
                    )
                },
                retrySleep: { _ in },
                connectionIdStore: connectionIdStore,
                onUnauthorized: { recorder.recordUnauthorized($0) }
            )

            let rotateTask = Task {
                await socket1Created.wait()
                try await profileStore.saveProfile(profile, bearerToken: "cds_new")
                connectionIdStore.set("wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", baseURL: baseURL, owner: UUID())
                await allowStaleClose.release()
            }

            var seen: [DeskSessionEvent] = []
            for await event in client.streamSessionEvents(sessionId: "sess-rotate") {
                seen.append(event)
                if seen.count == 2 { break }
            }
            try await rotateTask.value

            let (authHeaders, unauthorizedIds, connIdOnSecondSocket) = recorder.snapshot()
            XCTAssertEqual(authHeaders, ["Bearer cds_old", "Bearer cds_new"])
            XCTAssertTrue(unauthorizedIds.isEmpty)
            XCTAssertEqual(connIdOnSecondSocket, "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
            XCTAssertEqual(seen, [.disconnected(sessionId: "sess-rotate"), .resync(sessionId: "sess-rotate")])
        }
    }

    @MainActor
    func testNewHelloConnectionIdTriggersActiveSessionRefetchWithUpdatedHeader() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-refetch.tail.ts.net"))
        let connectionIdStore = RealtimeConnectionIdStore()
        let tokenStore = ConnectionIdTestTokenStore()
        let apiClient = AgentFlowAPIClient(session: makeCapturedURLSession(), connectionIdStore: connectionIdStore)
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let profile = RemoteHostProfile(id: "refetch-host", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(profile, bearerToken: "cds_refetch")
        _ = try await profileStore.selectProfile(id: profile.id)

        ConnectionIdCaptureURLProtocol.reset { request in
            let url = try XCTUnwrap(request.url)
            let connHeader = request.value(forHTTPHeaderField: "X-AF-Connection-Id")
            let response = try XCTUnwrap(HTTPURLResponse(url: url, statusCode: 200, httpVersion: nil, headerFields: nil))
            let controlFields = connHeader.map { ",\"controllable\":true,\"controlId\":\"grant-for-\($0)\"" } ?? ""
            let body = """
            {"session":{"id":"sess-refetch","projectId":"proj-1","title":"Parent","status":"running","role":"agent","provider":"claude"},
             "items":[{"turnId":"t-1","position":1,"item":{"id":"item-1","kind":"subagent","status":"in_progress","childThreadId":"child-1"\(controlFields)}}]}
            """
            return (response, Data(body.utf8))
        }

        let repo = LiveAgentFlowRepository(apiClient: apiClient, profileStore: profileStore, signer: ConnectionIdStubSigner())
        let store = AppStores.makeProjectSessionStore(
            projectRepo: repo,
            onClearRealtimeConnectionId: { connectionIdStore.clearAll() }
        )
        store.send(.open(sessionId: "sess-refetch", projectName: "desk", cachedSession: makeRunningSession(id: "sess-refetch")))
        await waitUntil { !store.state.isFetching && store.state.observedSubagents.count == 1 }
        XCTAssertNil(store.state.observedSubagents.first?.effectiveControlId)

        let socket = ConnectionIdTestSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":50,"connectionId":"wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#),
            .suspendUntilCancelled
        ])
        let realtimeClient = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in socket },
            retrySleep: { _ in },
            connectionIdStore: connectionIdStore
        )

        let streamTask = Task { @MainActor in
            for await event in realtimeClient.streamSessionEvents(sessionId: "sess-refetch") {
                if Task.isCancelled { break }
                ProjectSessionView.handleRealtimeEvent(event, store: store)
            }
        }
        await waitUntil { store.state.observedSubagents.first?.effectiveControlId == "grant-for-wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }
        streamTask.cancel()
        await streamTask.value

        let captured = ConnectionIdCaptureURLProtocol.snapshot()
        XCTAssertEqual(captured.count, 2)
        XCTAssertNil(captured[0].request.value(forHTTPHeaderField: "X-AF-Connection-Id"))
        XCTAssertEqual(captured[1].request.value(forHTTPHeaderField: "X-AF-Connection-Id"), "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        XCTAssertEqual(store.state.observedSubagents.first?.effectiveControlId, "grant-for-wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    }

    func testExternalInvalidationCancelsLiveSocketAndReconnectsWithFreshConnectionId() async throws {
        let baseURL = try XCTUnwrap(URL(string: "https://desk-inval.tail.ts.net"))
        let connectionIdStore = RealtimeConnectionIdStore()
        let tokenStore = ConnectionIdTestTokenStore()
        let profileStore = RemoteProfileStore(
            tokenStore: tokenStore,
            apiClient: AgentFlowAPIClient(connectionIdStore: connectionIdStore)
        )
        let profile = RemoteHostProfile(id: "inval-host", label: "Desk", baseURL: baseURL, scope: .standard)
        try await profileStore.saveProfile(profile, bearerToken: "cds_inval")
        _ = try await profileStore.selectProfile(id: profile.id)

        let reconnectGate = TestGate()
        let socket1 = ConnectionIdTestSocket(steps: [
            .receive(#"{"type":"hello","protocolVersion":1,"seq":1,"connectionId":"wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}"#),
            .suspendUntilCancelled
        ])
        let socket2 = ConnectionIdTestSocket(steps: [
            .wait(reconnectGate),
            .receive(#"{"type":"hello","protocolVersion":1,"seq":2,"connectionId":"wsc_cccccccccccccccccccccccccccccccc"}"#),
            .suspendUntilCancelled
        ])

        final class InvalSocketQueue: @unchecked Sendable {
            private let lock = NSLock()
            private var sockets: [ConnectionIdTestSocket]
            init(_ sockets: [ConnectionIdTestSocket]) { self.sockets = sockets }
            func next() -> ConnectionIdTestSocket {
                lock.withLock {
                    if !sockets.isEmpty { return sockets.removeFirst() }
                    return ConnectionIdTestSocket(steps: [.suspendUntilCancelled])
                }
            }
        }

        let queue = InvalSocketQueue([socket1, socket2])
        let client = LiveDeskRoomRealtimeClient(
            profileStore: profileStore,
            webSocketFactory: { _ in queue.next() },
            retrySleep: { _ in },
            connectionIdStore: connectionIdStore
        )

        var seen: [(event: DeskSessionEvent, connId: String?)] = []
        for await event in client.streamSessionEvents(sessionId: "sess-inval") {
            seen.append((event, connectionIdStore.connectionId(for: baseURL)))
            if seen.count == 1 {
                connectionIdStore.clear(for: baseURL)
            } else if seen.count == 2 {
                await reconnectGate.release()
            } else if seen.count == 3 {
                break
            }
        }

        XCTAssertEqual(seen.count, 3)
        XCTAssertEqual(seen[0].event, .resync(sessionId: "sess-inval"))
        XCTAssertEqual(seen[0].connId, "wsc_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        XCTAssertEqual(seen[1].event, .disconnected(sessionId: "sess-inval"))
        XCTAssertNil(seen[1].connId)
        XCTAssertEqual(seen[2].event, .resync(sessionId: "sess-inval"))
        XCTAssertEqual(seen[2].connId, "wsc_cccccccccccccccccccccccccccccccc")
    }

    func testStaleStopResponseWithOldControlIdDoesNotOverwriteNewStoppingPhase() {
        let reducer = ProjectSessionReducer()
        let session = makeRunningSession(id: "sess-a")
        let child1 = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-1")
        let child2 = makeControllableChild(id: "item-1", childThreadId: "child-1", controlId: "ctrl-2")

        var state = reducer.reduce(state: ProjectSessionState(), intent: .open(sessionId: "sess-a", projectName: "desk", cachedSession: session)).state
        state = reducer.reduce(state: state, intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child1]), generation: state.loadGeneration)).state
        state = reducer.reduce(state: state, intent: .stopSubagent(itemId: "item-1", sessionScope: .standard)).state
        XCTAssertEqual(state.subagentStopPhases["item-1"], .stopping(controlId: "ctrl-1"))

        let switched = reducer.reduce(state: state, intent: .open(sessionId: "sess-b", projectName: "desk", cachedSession: makeRunningSession(id: "sess-b")))
        XCTAssertTrue(switched.effects.contains(.cancelPendingStopSubagents))

        state = reducer.reduce(state: switched.state, intent: .open(sessionId: "sess-a", projectName: "desk", cachedSession: session)).state
        state = reducer.reduce(state: state, intent: .loaded(ProjectSessionDetail(session: session, observedSubagents: [child2]), generation: state.loadGeneration)).state
        state = reducer.reduce(state: state, intent: .stopSubagent(itemId: "item-1", sessionScope: .standard)).state
        XCTAssertEqual(state.subagentStopPhases["item-1"], .stopping(controlId: "ctrl-2"))

        let afterStaleAccept = reducer.reduce(
            state: state,
            intent: .subagentStopAccepted(sessionId: "sess-a", itemId: "item-1", controlId: "ctrl-1", status: .requested)
        ).state
        XCTAssertEqual(afterStaleAccept.subagentStopPhases["item-1"], .stopping(controlId: "ctrl-2"))

        let afterStaleFail = reducer.reduce(
            state: afterStaleAccept,
            intent: .subagentStopFailed(sessionId: "sess-a", itemId: "item-1", controlId: "ctrl-1", code: "subagent_stale", message: "stale")
        ).state
        XCTAssertEqual(afterStaleFail.subagentStopPhases["item-1"], .stopping(controlId: "ctrl-2"))

        let afterCurrentAccept = reducer.reduce(
            state: afterStaleFail,
            intent: .subagentStopAccepted(sessionId: "sess-a", itemId: "item-1", controlId: "ctrl-2", status: .requested)
        ).state
        XCTAssertEqual(afterCurrentAccept.subagentStopPhases["item-1"], .requested)
    }
}
