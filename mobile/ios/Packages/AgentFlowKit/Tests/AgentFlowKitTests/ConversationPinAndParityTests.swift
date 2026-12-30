import Foundation
import SwiftUI
import XCTest
@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures

final class ConversationPinAndParityTests: XCTestCase {
    func testSessionPinnedAtDecodesFromSnapshotDTO() throws {
        let json = """
        {
          "sessions": [
            {"id": "s-pinned", "projectId": "p-1", "title": "Pinned", "status": "idle", "pinnedAt": "2026-12-28T10:00:00.500Z"},
            {"id": "s-null", "projectId": "p-1", "title": "Unpinned", "status": "idle", "pinnedAt": null},
            {"id": "s-missing", "projectId": "p-1", "title": "Missing", "status": "idle"}
          ]
        }
        """
        let snapshot = try JSONDecoder().decode(SnapshotResponseDTO.self, from: Data(json.utf8))
        let sessions = try XCTUnwrap(snapshot.sessions).map { DtoMapper.mapProjectSession($0) }
        XCTAssertEqual(sessions[0].pinnedAt, "2026-12-28T10:00:00.500Z")
        XCTAssertTrue(sessions[0].isPinned)
        XCTAssertNil(sessions[1].pinnedAt)
        XCTAssertFalse(sessions[1].isPinned)
        XCTAssertNil(sessions[2].pinnedAt)
        XCTAssertFalse(sessions[2].isPinned)
    }

    func testConversationPinOrderingSortsDescTieBreaksIdAndDeduplicates() {
        let older = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "Older", status: "idle", pinnedAt: "2026-12-28T08:00:00Z")
        let tieB = ProjectSessionSummary(id: "s-b", projectId: "p-1", title: "Tie B", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let tieA = ProjectSessionSummary(id: "s-a", projectId: "p-2", title: "Tie A", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let archivedPinned = ProjectSessionSummary(id: "s-arch", projectId: "p-1", title: "Archived", status: "idle", archivedAt: "2026-12-28T10:00:00Z", pinnedAt: "2026-12-28T10:00:00Z")
        let dup = ProjectSessionSummary(id: "s-a", projectId: "p-2", title: "Tie A Dup", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let generalPinned = ProjectSessionSummary(id: "s-gen", projectId: "", title: "General", status: "idle", pinnedAt: "2026-12-28T11:00:00Z")
        let unpinned = ProjectSessionSummary(id: "s-u", projectId: "p-1", title: "Unpinned", status: "idle")

        let p1 = ProjectSummary(id: "p-1", name: "Alpha", path: "/alpha", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [older, tieB, archivedPinned, unpinned])
        let p2 = ProjectSummary(id: "p-2", name: "Beta", path: "/beta", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [tieA, dup])

        let allPinned = ConversationPinOrdering.collectPinned(projects: [p1, p2], projectlessSessions: [generalPinned], includeProjectless: true)
        XCTAssertEqual(allPinned.map(\.id), ["s-gen", "s-a", "s-b", "s-1"])
        XCTAssertNil(allPinned[0].project)
        XCTAssertEqual(allPinned[1].project?.name, "Beta")

        let projectOnly = ConversationPinOrdering.collectPinned(projects: [p1, p2], projectlessSessions: [generalPinned], includeProjectless: false)
        XCTAssertEqual(projectOnly.map(\.id), ["s-a", "s-b", "s-1"])

        let detailOrder = ConversationPinOrdering.sortedForProjectDetail([unpinned, older, tieB, archivedPinned])
        XCTAssertEqual(detailOrder.map(\.id), ["s-b", "s-1", "s-u", "s-arch"])
        XCTAssertFalse(archivedPinned.isPinned)
        XCTAssertNil(archivedPinned.withPinnedAt("2026-12-28T12:00:00Z").pinnedAt)
        XCTAssertEqual(older.withModel("m-1").withAutonomy(SessionAutonomy(requested: "auto")).withLinkedCardState(.working).pinnedAt, "2026-12-28T08:00:00Z")
    }

    func testRealtimeAndReducersPropagatePinnedAt() {
        let setFrame = #"{"type":"events","events":[{"seq":1,"type":"session.updated","payload":{"session":{"id":"s-1","status":"idle","pinnedAt":"2026-12-28T10:15:00Z"}}}]}"#
        let clearFrame = #"{"type":"events","events":[{"seq":2,"type":"session.updated","payload":{"session":{"id":"s-1","status":"idle","pinnedAt":null}}}]}"#
        let setEvents = DeskRealtimeFrameParser.parseSessionEvents(from: Data(setFrame.utf8), sessionId: "s-1")
        XCTAssertTrue(setEvents.contains(.pinnedUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")))
        let clearEvents = DeskRealtimeFrameParser.parseSessionEvents(from: Data(clearFrame.utf8), sessionId: "s-1")
        XCTAssertTrue(clearEvents.contains(.pinnedUpdated(sessionId: "s-1", pinnedAt: nil)))

        let session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "One", status: "idle")
        let project = ProjectSummary(id: "p-1", name: "Alpha", path: "/a", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [session])
        let general = ProjectSessionSummary(id: "s-g", projectId: "", title: "Gen", status: "idle")
        var projectsState = ProjectsState(projects: [project], projectlessSessions: [general])
        projectsState = ProjectsReducer().reduce(state: projectsState, intent: .sessionPinUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")).state
        projectsState = ProjectsReducer().reduce(state: projectsState, intent: .sessionPinUpdated(sessionId: "s-g", pinnedAt: "2026-12-28T10:20:00Z")).state
        XCTAssertEqual(projectsState.projects.first?.sessions.first?.pinnedAt, "2026-12-28T10:15:00Z")
        XCTAssertEqual(projectsState.projectlessSessions.first?.pinnedAt, "2026-12-28T10:20:00Z")

        var sessionState = ProjectSessionState(sessionId: "s-1", session: session)
        sessionState = ProjectSessionReducer().reduce(state: sessionState, intent: .realtimePinnedUpdated(sessionId: "s-1", pinnedAt: "2026-12-28T10:15:00Z")).state
        XCTAssertEqual(sessionState.session?.pinnedAt, "2026-12-28T10:15:00Z")
        sessionState = ProjectSessionReducer().reduce(state: sessionState, intent: .realtimePinnedUpdated(sessionId: "s-1", pinnedAt: nil)).state
        XCTAssertNil(sessionState.session?.pinnedAt)
    }

    @MainActor
    func testWorkspaceClientPinPatchAndSearchIncludeArchived() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PinParityURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: PinParityTokenStore(), apiClient: api)
        let baseURL = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let profile = RemoteHostProfile(id: baseURL.absoluteString, label: "Desk", baseURL: baseURL, scope: .standard)
        try await profiles.saveProfile(profile, bearerToken: "tok_test")
        _ = try await profiles.selectProfile(id: profile.id)
        let workspace = WorkspaceClient(api: api, profiles: profiles, host: profile)

        PinParityURLProtocol.configure([
            (200, #"{"id":"s-1","projectId":"p-1","title":"One","status":"idle","pinnedAt":"2026-12-28T12:00:00Z"}"#),
            (200, #"{"id":"s-1","projectId":"p-1","title":"One","status":"idle","pinnedAt":null}"#),
            (200, #"{"hits":[],"nextCursor":null}"#),
            (200, #"{"hits":[],"nextCursor":null}"#)
        ])

        let pinned = try await workspace.setSessionPinned(sessionId: "s-1", pinned: true)
        XCTAssertEqual(pinned.pinnedAt, "2026-12-28T12:00:00Z")
        let unpinned = try await workspace.setSessionPinned(sessionId: "s-1", pinned: false)
        XCTAssertNil(unpinned.pinnedAt)
        _ = try await workspace.search("hello", projectId: "p-1", cursor: nil, includeArchived: true)
        _ = try await workspace.search("hello", projectId: nil, cursor: nil, includeArchived: false)

        let requests = PinParityURLProtocol.capturedRequests()
        XCTAssertEqual(requests.count, 4)
        XCTAssertEqual(requests[0].method, "PATCH")
        XCTAssertEqual(requests[0].path, "/api/sessions/s-1")
        XCTAssertEqual(requests[0].bodyJSON?["pinned"] as? Bool, true)
        XCTAssertEqual(requests[1].method, "PATCH")
        XCTAssertEqual(requests[1].bodyJSON?["pinned"] as? Bool, false)
        XCTAssertEqual(requests[2].queryItems["includeArchived"], "true")
        XCTAssertEqual(requests[2].queryItems["projectId"], "p-1")
        XCTAssertEqual(requests[3].queryItems["includeArchived"], "false")
    }

    func testCrossPlatformParityTokensAndLabels() {
        XCTAssertEqual(NaraUsageTab.allCases, [.limits, .tokens, .cost])
        XCTAssertEqual(NaraUsageTab.allCases.map(\.labelKo), ["한도", "토큰", "비용"])

        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("Default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.localizedModelLabel("Model X"), "Model X")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: nil), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: "Default (recommended)"), "기본 (권장)")
        XCTAssertEqual(ComposerModelFormatters.defaultOptionSubtitle(currentModel: "Model X"), "기본 (권장) · Model X")
        XCTAssertEqual(ComposerModelFormatters.chipTitle(selection: nil, current: "Default (recommended)"), "기본 (권장)")

        XCTAssertEqual(DeskPreference.accounts.rawValue, "모델 · 계정")
        XCTAssertEqual(DeskPreference.permissions.rawValue, "권한 · 프로젝트")
        XCTAssertEqual(DeskPreference.connectors.rawValue, "연결 · 채널")

        for palette in [AgentFlowPalette.dark, .light] {
            XCTAssertEqual(palette.selectionMark(selected: true), palette.radioSelected)
            XCTAssertEqual(palette.selectionMark(selected: false), palette.fg4)
            XCTAssertNotEqual(palette.selectionMark(selected: true), palette.accent)
        }

        let agentsOnly = NaraLiveActivityState.resolve(deviceCount: 0, activeDeviceName: nil, activeAgentCount: 3, totalAgentCount: 5)
        if case .agentsOnly(_, _, let label, _) = agentsOnly {
            XCTAssertEqual(label, "3/5 실행 중")
        } else {
            XCTFail("Expected agentsOnly state")
        }
        let multiDevices = NaraLiveActivityState.resolve(deviceCount: 2, activeDeviceName: "Pixel 10", activeAgentCount: 0, totalAgentCount: 0)
        if case .devicesOnly(_, let label, _, _, _) = multiDevices {
            XCTAssertEqual(label, "기기 2대 열림")
        } else {
            XCTFail("Expected devicesOnly state")
        }
    }

    func testPinnedBeforeHandlesEqualUTCInstantsAndStrictWeakOrdering() {
        let utcZ = ProjectSessionSummary(id: "s-a", projectId: "p-1", title: "UTC Z", status: "idle", pinnedAt: "2026-12-28T09:00:00Z")
        let utcMillis = ProjectSessionSummary(id: "s-b", projectId: "p-1", title: "UTC ms", status: "idle", pinnedAt: "2026-12-28T09:00:00.000Z")
        let plusNine = ProjectSessionSummary(id: "s-c", projectId: "p-1", title: "+09:00", status: "idle", pinnedAt: "2026-12-28T18:00:00+09:00")
        let newer = ProjectSessionSummary(id: "s-z", projectId: "p-1", title: "Newer", status: "idle", pinnedAt: "2026-12-28T09:00:01Z")
        let invalidA = ProjectSessionSummary(id: "s-i1", projectId: "p-1", title: "Invalid A", status: "idle", pinnedAt: "not-a-date-a")
        let invalidB = ProjectSessionSummary(id: "s-i2", projectId: "p-1", title: "Invalid B", status: "idle", pinnedAt: "not-a-date-b")
        let nilPin = ProjectSessionSummary(id: "s-n", projectId: "p-1", title: "Nil", status: "idle", pinnedAt: nil)

        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(utcZ, utcMillis))
        XCTAssertFalse(ConversationPinOrdering.pinnedBefore(utcMillis, utcZ))
        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(utcMillis, plusNine))
        XCTAssertFalse(ConversationPinOrdering.pinnedBefore(plusNine, utcMillis))
        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(utcZ, plusNine))
        XCTAssertFalse(ConversationPinOrdering.pinnedBefore(plusNine, utcZ))

        let all = [nilPin, invalidA, invalidB, plusNine, utcMillis, utcZ, newer]
        for a in all {
            XCTAssertFalse(ConversationPinOrdering.pinnedBefore(a, a))
            for b in all {
                if ConversationPinOrdering.pinnedBefore(a, b) {
                    XCTAssertFalse(ConversationPinOrdering.pinnedBefore(b, a))
                }
                for c in all {
                    if ConversationPinOrdering.pinnedBefore(a, b) && ConversationPinOrdering.pinnedBefore(b, c) {
                        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(a, c))
                    }
                }
            }
        }

        let sorted = all.sorted(by: ConversationPinOrdering.pinnedBefore)
        XCTAssertEqual(sorted.map(\.id), ["s-z", "s-a", "s-b", "s-c", "s-i2", "s-i1", "s-n"])
    }

    func testFilterHitsRetainsArchivedHitsOnlyWhenAllowed() {
        let project = ProjectSummary(id: "p-1", name: "Alpha", path: "/alpha", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [])
        let activeSession = ProjectSessionSummary(id: "s-active", projectId: "p-1", title: "Active", status: "running", provider: "codex")
        let activeEntry = PrioritizedProjectSession(
            project: project,
            session: activeSession,
            requestTitle: nil,
            needsYou: false,
            isRunning: true,
            isUnread: false
        )
        let entryMap = ["s-active": activeEntry]
        let hits = [
            TranscriptPage.Hit(sessionId: "s-active", itemId: "m-1", snippet: "active hit"),
            TranscriptPage.Hit(sessionId: "s-archived", itemId: "m-2", snippet: "archived hit")
        ]

        let excluded = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: false,
            projectId: nil,
            provider: nil,
            statusFilter: .all
        )
        XCTAssertEqual(excluded.map(\.sessionId), ["s-active"])

        let included = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: true,
            projectId: nil,
            provider: nil,
            statusFilter: .all
        )
        XCTAssertEqual(included.map(\.sessionId), ["s-active", "s-archived"])

        let includedForProject = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: true,
            projectId: "p-1",
            provider: nil,
            statusFilter: .all
        )
        XCTAssertEqual(includedForProject.map(\.sessionId), ["s-active", "s-archived"])

        let filteredByProvider = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: true,
            projectId: nil,
            provider: "codex",
            statusFilter: .all
        )
        XCTAssertEqual(filteredByProvider.map(\.sessionId), ["s-active"])

        let filteredByStatus = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: true,
            projectId: nil,
            provider: nil,
            statusFilter: .running
        )
        XCTAssertEqual(filteredByStatus.map(\.sessionId), ["s-active"])

        let filteredProjectless = TranscriptSearch.filterHits(
            hits,
            entryBySessionId: entryMap,
            includeArchived: true,
            projectId: "__projectless__",
            provider: nil,
            statusFilter: .all
        )
        XCTAssertTrue(filteredProjectless.isEmpty)
    }

    func testProjectsSearchDeduplicatesPinnedConversationsInBothPaths() {
        let project = ProjectSummary(id: "p-1", name: "Alpha", path: "/alpha", activeSessions: 2, needsYouCount: 0, cardState: .idle, sessions: [])
        let pinned = ProjectSessionSummary(id: "s-pin", projectId: "p-1", title: "Pinned", status: "idle", pinnedAt: "2026-12-28T10:00:00Z")
        let regular = ProjectSessionSummary(id: "s-reg", projectId: "p-1", title: "Regular", status: "idle")
        let rootItems = [
            PrioritizedProjectSession(project: project, session: pinned, requestTitle: nil, needsYou: false, isRunning: false, isUnread: false),
            PrioritizedProjectSession(project: project, session: regular, requestTitle: nil, needsYou: false, isRunning: false, isUnread: false)
        ]
        let textMatches = [
            WorkspaceMatches.Conversation(project: project, session: pinned),
            WorkspaceMatches.Conversation(project: project, session: regular)
        ]

        let filterOnly = EvidenceListView.deduplicatedSearchConversations(
            rootItems: rootItems,
            textMatches: [],
            excludingSessionIds: ["s-pin"],
            useFilterOnly: true
        )
        XCTAssertEqual(filterOnly.map(\.session.id), ["s-reg"])

        let merged = EvidenceListView.deduplicatedSearchConversations(
            rootItems: rootItems,
            textMatches: textMatches,
            excludingSessionIds: ["s-pin"],
            useFilterOnly: false
        )
        XCTAssertEqual(merged.map(\.session.id), ["s-reg"])
    }

    func testCollapsedPinnedSectionDoesNotReexpandWhenFilterClears() {
        let allFive: Set<String> = ["s-1", "s-2", "s-3", "s-4", "s-5"]
        let initial = NaraPinnedConversationsSection.nextExpansionState(
            currentExpanded: false,
            seenIds: [],
            allPinnedIds: allFive
        )
        XCTAssertFalse(initial.isExpanded)
        XCTAssertEqual(initial.seenIds, allFive)

        let filtered = NaraPinnedConversationsSection.nextExpansionState(
            currentExpanded: initial.isExpanded,
            seenIds: initial.seenIds,
            allPinnedIds: allFive
        )
        XCTAssertFalse(filtered.isExpanded)
        XCTAssertEqual(filtered.seenIds, allFive)

        let cleared = NaraPinnedConversationsSection.nextExpansionState(
            currentExpanded: filtered.isExpanded,
            seenIds: filtered.seenIds,
            allPinnedIds: allFive
        )
        XCTAssertFalse(cleared.isExpanded)
        XCTAssertEqual(cleared.seenIds, allFive)

        let addedSixth = NaraPinnedConversationsSection.nextExpansionState(
            currentExpanded: cleared.isExpanded,
            seenIds: cleared.seenIds,
            allPinnedIds: allFive.union(["s-6"])
        )
        XCTAssertTrue(addedSixth.isExpanded)
        XCTAssertEqual(addedSixth.seenIds, allFive.union(["s-6"]))
    }

    @MainActor
    func testConversationPinCoordinatorSerializesRapidTogglesAndPreservesBaseline() async {
        let coordinator = ConversationPinCoordinator()
        var currentState: String? = nil
        var errors: [String] = []
        var callLog: [String] = []
        var firstContinuation: CheckedContinuation<String?, Error>?
        var secondContinuation: CheckedContinuation<String?, Error>?
        var firstStarted: CheckedContinuation<Void, Never>?
        var secondStarted: CheckedContinuation<Void, Never>?

        let firstReady = Task { @MainActor in
            await withCheckedContinuation { cont in firstStarted = cont }
        }
        let secondReady = Task { @MainActor in
            await withCheckedContinuation { cont in secondStarted = cont }
        }

        coordinator.submit(
            key: "host:1:s-1",
            currentPinnedAt: nil,
            optimisticPinnedAt: "2026-12-28T00:00:00Z",
            applyOptimistic: { currentState = $0 },
            perform: {
                callLog.append("first")
                firstStarted?.resume()
                firstStarted = nil
                return try await withCheckedThrowingContinuation { cont in
                    firstContinuation = cont
                }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onCommit: { currentState = $0 },
            onRollback: { currentState = $0 },
            onError: { errors.append($0.localizedDescription) }
        )
        await firstReady.value

        coordinator.submit(
            key: "host:1:s-1",
            currentPinnedAt: currentState,
            optimisticPinnedAt: nil,
            applyOptimistic: { currentState = $0 },
            perform: {
                callLog.append("second")
                secondStarted?.resume()
                secondStarted = nil
                return try await withCheckedThrowingContinuation { cont in
                    secondContinuation = cont
                }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onCommit: { currentState = $0 },
            onRollback: { currentState = $0 },
            onError: { errors.append($0.localizedDescription) }
        )

        XCTAssertEqual(callLog, ["first"])
        XCTAssertNil(currentState)

        firstContinuation?.resume(returning: "2026-12-28T10:00:00.000Z")
        await secondReady.value

        XCTAssertEqual(callLog, ["first", "second"])
        XCTAssertNil(currentState)
        XCTAssertTrue(errors.isEmpty)

        secondContinuation?.resume(throwing: URLError(.timedOut))
        for _ in 0..<20 where errors.isEmpty {
            await Task.yield()
        }

        XCTAssertEqual(currentState, "2026-12-28T10:00:00.000Z")
        XCTAssertEqual(errors.count, 1)

        var staleState: String? = nil
        var staleErrors: [String] = []
        var staleFirstCont: CheckedContinuation<String?, Error>?
        var staleSecondCont: CheckedContinuation<String?, Error>?
        var staleFirstStarted: CheckedContinuation<Void, Never>?
        var staleSecondStarted: CheckedContinuation<Void, Never>?
        let staleFirstReady = Task { @MainActor in
            await withCheckedContinuation { cont in staleFirstStarted = cont }
        }
        let staleSecondReady = Task { @MainActor in
            await withCheckedContinuation { cont in staleSecondStarted = cont }
        }

        coordinator.submit(
            key: "host:1:s-2",
            currentPinnedAt: nil,
            optimisticPinnedAt: "2026-12-28T01:00:00Z",
            applyOptimistic: { staleState = $0 },
            perform: {
                staleFirstStarted?.resume()
                staleFirstStarted = nil
                return try await withCheckedThrowingContinuation { cont in staleFirstCont = cont }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onCommit: { staleState = $0 },
            onRollback: { staleState = $0 },
            onError: { staleErrors.append($0.localizedDescription) }
        )
        await staleFirstReady.value

        coordinator.submit(
            key: "host:1:s-2",
            currentPinnedAt: staleState,
            optimisticPinnedAt: nil,
            applyOptimistic: { staleState = $0 },
            perform: {
                staleSecondStarted?.resume()
                staleSecondStarted = nil
                return try await withCheckedThrowingContinuation { cont in staleSecondCont = cont }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onCommit: { staleState = $0 },
            onRollback: { staleState = $0 },
            onError: { staleErrors.append($0.localizedDescription) }
        )

        staleFirstCont?.resume(throwing: URLError(.cannotConnectToHost))
        await staleSecondReady.value
        XCTAssertTrue(staleErrors.isEmpty)
        XCTAssertNil(staleState)

        staleSecondCont?.resume(returning: nil)
        for _ in 0..<20 {
            await Task.yield()
        }
        XCTAssertNil(staleState)
        XCTAssertTrue(staleErrors.isEmpty)
    }

    @MainActor
    func testConversationPinCoordinatorRollsBackAllTouchedStores() async {
        let coordinator = ConversationPinCoordinator()
        let session = ProjectSessionSummary(id: "s-1", projectId: "p-1", title: "One", status: "idle", pinnedAt: nil)
        let project = ProjectSummary(id: "p-1", name: "Alpha", path: "/alpha", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [session])
        let directory = ProjectsStore(
            initialState: ProjectsState(projects: [project]),
            reducer: ProjectsReducer()
        ) { _, _ in }
        let store = ProjectSessionStore(
            initialState: ProjectSessionState(sessionId: "s-1", session: session),
            reducer: ProjectSessionReducer()
        ) { _, _ in }

        var directoryEvents: [String?] = []
        directory.onReduced = { intent, _ in
            if case .sessionPinUpdated("s-1", let value) = intent {
                directoryEvents.append(value)
            }
        }
        var storeEvents: [String?] = []
        store.onReduced = { intent, _ in
            if case .realtimePinnedUpdated("s-1", let value) = intent {
                storeEvents.append(value)
            }
        }

        var errors: [String] = []
        var firstContinuation: CheckedContinuation<String?, Error>?
        var secondContinuation: CheckedContinuation<String?, Error>?
        var firstStarted: CheckedContinuation<Void, Never>?
        var secondStarted: CheckedContinuation<Void, Never>?
        let firstReady = Task { @MainActor in
            await withCheckedContinuation { cont in firstStarted = cont }
        }
        let secondReady = Task { @MainActor in
            await withCheckedContinuation { cont in secondStarted = cont }
        }

        let optimisticPin = "2026-12-28T10:00:00Z"
        coordinator.submit(
            key: "host:1:s-1",
            sessionId: "s-1",
            projects: directory,
            sessionStore: store,
            currentPinnedAt: nil,
            optimisticPinnedAt: optimisticPin,
            applyOptimistic: { value in
                directory.send(.sessionPinUpdated(sessionId: "s-1", pinnedAt: value))
                store.send(.realtimePinnedUpdated(sessionId: "s-1", pinnedAt: value))
            },
            perform: {
                firstStarted?.resume()
                firstStarted = nil
                return try await withCheckedThrowingContinuation { cont in
                    firstContinuation = cont
                }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onError: { errors.append($0.localizedDescription) }
        )
        await firstReady.value

        coordinator.submit(
            key: "host:1:s-1",
            sessionId: "s-1",
            projects: directory,
            sessionStore: nil,
            currentPinnedAt: directory.state.projects.first?.sessions.first?.pinnedAt,
            optimisticPinnedAt: nil,
            applyOptimistic: { value in
                directory.send(.sessionPinUpdated(sessionId: "s-1", pinnedAt: value))
            },
            perform: {
                secondStarted?.resume()
                secondStarted = nil
                return try await withCheckedThrowingContinuation { cont in
                    secondContinuation = cont
                }
            },
            isAccepted: { true },
            isErrorAccepted: { _ in true },
            onError: { errors.append($0.localizedDescription) }
        )

        XCTAssertNil(directory.state.projects.first?.sessions.first?.pinnedAt)
        XCTAssertEqual(store.state.session?.pinnedAt, optimisticPin)

        firstContinuation?.resume(throwing: URLError(.cannotConnectToHost))
        await secondReady.value
        XCTAssertTrue(errors.isEmpty)
        XCTAssertEqual(store.state.session?.pinnedAt, optimisticPin)

        secondContinuation?.resume(throwing: URLError(.timedOut))
        for _ in 0..<20 where errors.isEmpty {
            await Task.yield()
        }

        XCTAssertNil(directory.state.projects.first?.sessions.first?.pinnedAt)
        XCTAssertNil(store.state.session?.pinnedAt)
        XCTAssertEqual(directoryEvents, [optimisticPin, nil, nil])
        XCTAssertEqual(storeEvents, [optimisticPin, nil])
        XCTAssertEqual(errors.count, 1)
    }

    func testTimestampParsingMatchesISO8601FormatterAcrossFormatsAndCalendarEdges() throws {
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        let standard = ISO8601DateFormatter()
        standard.formatOptions = [.withInternetDateTime]

        var inputs = [
            "2026-12-30T04:18:14.687949+00:00", "2026-02-30T00:00:00Z", "2027-02-29T00:00:00Z",
            "2026-04-31T00:00:00Z", "2026-00-10T00:00:00Z", "2026-13-01T00:00:00Z", "2026-12-00T00:00:00Z",
            "2026-12-30T24:00:00Z", "2026-12-30T04:60:00Z", "2026-12-30T23:59:60Z", "2026-12-30t04:15:00z",
            "2026-12-30T04:15:00.123+09:00", "2026-12-30T04:15:00-00:00", "2026-12-30T04:15:00+0000",
            "2026-12-30T04:15:00.Z", "2026-12-30T04:15:00.12x4Z", "2026-12-30T04:15:00.123x+00:00",
            "2026-12-30T04:15:00,123Z", "2026-12-30 04:15:00Z", "2026-12-30T04:15:00", "2026-12-30",
            "+026-12-30T04:15:00Z", "0001-01-01T00:00:00Z", "1582-10-10T00:00:00Z", "", "+00:00"
        ]
        let fractions = ["", ".1", ".12", ".123", ".9999", ".00099", ".687949", ".1239999", ".99999999", ".123456789", ".1234567891"]
        let days = ["01-01", "02-28", "02-29", "03-01", "04-30", "12-31"]
        var step = 0
        for year in [1582, 1583, 1600, 1900, 1969, 1970, 2000, 2001, 2024, 2026, 2100, 9999] {
            for day in days {
                for fraction in fractions {
                    let clock = String(format: "%02d:%02d:%02d", step * 7 % 24, step * 11 % 60, step * 13 % 60)
                    inputs.append("\(year)-\(day)T\(clock)\(fraction)\(step % 2 == 0 ? "Z" : "+00:00")")
                    step += 1
                }
            }
        }
        for input in inputs {
            let expected = fractional.date(from: input) ?? standard.date(from: input)
            XCTAssertEqual(ConversationPinOrdering.parseTimestamp(input), expected, input)
            XCTAssertEqual(ConversationPinOrdering.parseTimestamp(" \(input)\n"), expected, input)
        }

        let decoded = try JSONDecoder().decode(
            [FlexibleTimestamp].self,
            from: Data(#"["2026-12-30T04:18:14.687949+00:00", 1767068294687, 1767068294687.5, "1767068294687", null, true]"#.utf8)
        )
        XCTAssertEqual(decoded.map(\.text), ["2026-12-30T04:18:14.687949+00:00", nil, nil, "1767068294687", nil, nil])
        XCTAssertEqual(decoded.map(\.date), [
            fractional.date(from: "2026-12-30T04:18:14.687949+00:00"),
            Date(timeIntervalSince1970: 1_767_068_294.687),
            Date(timeIntervalSince1970: 1_767_068_294.6875),
            nil, nil, nil
        ])
    }

    func testPreParsedTimestampsAndDrawerGroupsCacheBox() throws {
        let pinnedOld = ProjectSessionSummary(
            id: "s-old",
            projectId: "p1",
            title: "Old Pin",
            status: "idle",
            updatedAt: Date(timeIntervalSince1970: 100),
            pinnedAt: "2026-12-28T09:00:00Z",
            createdAt: "2026-12-27T01:00:00.250Z"
        )
        let pinnedNew = ProjectSessionSummary(
            id: "s-new",
            projectId: "p1",
            title: "New Pin",
            status: "idle",
            updatedAt: Date(timeIntervalSince1970: 200),
            pinnedAt: "2026-12-28T10:00:00.500Z"
        )
        XCTAssertNotNil(pinnedOld.pinnedAtDate)
        XCTAssertNotNil(pinnedOld.createdAtDate)
        XCTAssertNotNil(pinnedNew.pinnedAtDate)
        XCTAssertTrue(ConversationPinOrdering.pinnedBefore(pinnedNew, pinnedOld))

        let copied = pinnedOld.withModel("m-2").withServiceTier("fast").withLinkedCardState(.working)
        XCTAssertEqual(copied.pinnedAtDate, pinnedOld.pinnedAtDate)
        XCTAssertEqual(copied.createdAtDate, pinnedOld.createdAtDate)
        XCTAssertEqual(copied.withPinnedAt(nil).createdAtDate, pinnedOld.createdAtDate)
        XCTAssertNil(copied.withPinnedAt(nil).pinnedAtDate)

        let encoded = try JSONEncoder().encode(pinnedOld)
        let decoded = try JSONDecoder().decode(ProjectSessionSummary.self, from: encoded)
        XCTAssertEqual(decoded.pinnedAtDate, pinnedOld.pinnedAtDate)
        XCTAssertEqual(decoded.createdAtDate, pinnedOld.createdAtDate)

        let running = ProjectSessionSummary(id: "s-run", projectId: "p1", title: "Running", status: "running", updatedAt: Date(timeIntervalSince1970: 300))
        let idle = ProjectSessionSummary(id: "s-idle", projectId: "p2", title: "Idle", status: "idle", updatedAt: Date(timeIntervalSince1970: 150))
        let general = ProjectSessionSummary(id: "s-gen", projectId: "", title: "General", status: "idle", updatedAt: Date(timeIntervalSince1970: 250))

        let p1 = ProjectSummary(id: "p1", name: "Alpha", path: "/a", activeSessions: 3, needsYouCount: 0, cardState: .working, sessions: [pinnedOld, pinnedNew, running])
        let p2 = ProjectSummary(id: "p2", name: "Beta", path: "/b", activeSessions: 1, needsYouCount: 0, cardState: .idle, sessions: [idle])

        var buildCount = 0
        let cache = HomeDrawerGroupsCacheBox { key in
            buildCount += 1
            return HomeDrawerSessionGroups.build(for: key)
        }
        let allKey = HomeDrawerGroupingKey(
            projects: [p1, p2],
            projectlessSessions: [general],
            workspaceContext: .empty,
            query: "",
            filter: .all
        )
        let allGroups = cache.groups(for: allKey)
        let allGroupsCached = cache.groups(for: allKey)
        XCTAssertEqual(buildCount, 1)
        XCTAssertEqual(allGroups, allGroupsCached)
        XCTAssertEqual(allGroups.pinned.map(\.id), ["s-new", "s-old"])
        XCTAssertEqual(allGroups.generalSessions.map(\.id), ["s-gen"])
        XCTAssertEqual(allGroups.visibleProjects.map(\.id), ["p1", "p2"])
        XCTAssertEqual(allGroups.sessionsByProjectId["p1"]?.map(\.session.id), ["s-run"])
        XCTAssertEqual(allGroups.sessionsByProjectId["p2"]?.map(\.session.id), ["s-idle"])

        let runningKey = HomeDrawerGroupingKey(
            projects: [p1, p2],
            projectlessSessions: [general],
            workspaceContext: .empty,
            query: "",
            filter: .running
        )
        let runningGroups = cache.groups(for: runningKey)
        XCTAssertEqual(buildCount, 2)
        XCTAssertEqual(runningGroups.visibleProjects.map(\.id), ["p1"])
        XCTAssertEqual(runningGroups.generalSessions, [])
        XCTAssertEqual(runningGroups.sessionsByProjectId["p1"]?.map(\.session.id), ["s-run"])
    }
}

private final class PinParityTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]
    func saveToken(_ token: String, forKey key: String) { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

private final class PinParityURLProtocol: URLProtocol, @unchecked Sendable {
    struct Captured {
        let method: String
        let path: String
        let queryItems: [String: String]
        let bodyJSON: [String: Any]?
    }

    private static let lock = NSLock()
    nonisolated(unsafe) private static var queue: [(Int, String)] = []
    nonisolated(unsafe) private static var captured: [Captured] = []

    static func configure(_ responses: [(Int, String)]) {
        lock.lock()
        queue = responses
        captured = []
        lock.unlock()
    }

    static func capturedRequests() -> [Captured] {
        lock.lock()
        defer { lock.unlock() }
        return captured
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        let bodyData: Data? = {
            if let httpBody = request.httpBody { return httpBody }
            guard let stream = request.httpBodyStream else { return nil }
            stream.open()
            defer { stream.close() }
            var data = Data()
            var buffer = [UInt8](repeating: 0, count: 1024)
            while stream.hasBytesAvailable {
                let count = stream.read(&buffer, maxLength: buffer.count)
                if count <= 0 { break }
                data.append(buffer, count: count)
            }
            return data.isEmpty ? nil : data
        }()
        let components = request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false) }
        let query = Dictionary(uniqueKeysWithValues: (components?.queryItems ?? []).map { ($0.name, $0.value ?? "") })
        let json = bodyData.flatMap { try? JSONSerialization.jsonObject(with: $0) as? [String: Any] }

        Self.lock.lock()
        Self.captured.append(Captured(
            method: request.httpMethod ?? "",
            path: components?.path ?? "",
            queryItems: query,
            bodyJSON: json
        ))
        let next = Self.queue.isEmpty ? (500, "{}") : Self.queue.removeFirst()
        Self.lock.unlock()

        let response = HTTPURLResponse(
            url: request.url ?? URL(string: "https://desk.tail.ts.net")!,
            statusCode: next.0,
            httpVersion: nil,
            headerFields: ["Content-Type": "application/json"]
        )!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data(next.1.utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
