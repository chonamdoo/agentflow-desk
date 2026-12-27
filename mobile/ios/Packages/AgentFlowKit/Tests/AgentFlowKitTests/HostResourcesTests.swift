@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

final class HostResourcesTests: XCTestCase {
    func testHostStatusDecodingSupportsPresentOmittedAndEmptyServers() throws {
        let legacyJSON = """
        {"mode":"normal","headlessHost":true,"canResume":false,"instanceId":"inst-legacy"}
        """
        let legacyDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(legacyJSON.utf8))
        let legacyStatus = try QaDtoMapper.mapHostStatus(legacyDto)
        XCTAssertNil(legacyStatus.hostResources)
        XCTAssertNil(legacyStatus.servers)

        let fullJSON = """
        {
          "mode":"normal",
          "headlessHost":false,
          "canResume":false,
          "instanceId":"inst-full",
          "hostResources":{
            "hostName":"맥북",
            "cpuCores":8,
            "loadAvg1m":7.5,
            "cpuBusyRatio":0.94,
            "overloaded":true,
            "pressureKind":"cpu",
            "memoryTotalBytes":34359738368,
            "memoryUsedBytes":25769803776,
            "diskTotalBytes":500000000000,
            "diskFreeBytes":1500000000,
            "diskLow":true,
            "waitingTasksCount":2,
            "sampledAt":"2026-12-26T09:00:00Z"
          },
          "servers":[
            {"port":5173,"host":"localhost","url":"http://localhost:5173","label":"vite","source":"project","projectId":"p1"}
          ]
        }
        """
        let fullDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(fullJSON.utf8))
        let fullStatus = try QaDtoMapper.mapHostStatus(fullDto)
        XCTAssertEqual(fullStatus.hostResources?.hostName, "맥북")
        XCTAssertEqual(fullStatus.hostResources?.cpuCores, 8)
        XCTAssertEqual(fullStatus.servers?.count, 1)
        XCTAssertEqual(fullStatus.servers?.first?.port, 5173)

        let emptyServersJSON = """
        {"mode":"normal","headlessHost":false,"canResume":false,"instanceId":"inst-empty","servers":[]}
        """
        let emptyDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(emptyServersJSON.utf8))
        let emptyStatus = try QaDtoMapper.mapHostStatus(emptyDto)
        XCTAssertEqual(emptyStatus.servers, [])
    }

    func testRealtimeParserPreservesOmittedServersVsExplicitEmptyArray() {
        let omittedFrame = """
        {
          "type":"events",
          "events":[
            {
              "type":"host.resources.changed",
              "payload":{
                "hostResources":{
                  "hostName":"남두맥",
                  "cpuCores":10,
                  "overloaded":true,
                  "pressureKind":"cpu",
                  "diskLow":false,
                  "waitingTasksCount":1,
                  "sampledAt":"2026-12-26T09:01:00Z"
                }
              }
            }
          ]
        }
        """
        let omittedEvents = HostResourcesRealtimeParser.parseEvents(from: Data(omittedFrame.utf8))
        XCTAssertEqual(omittedEvents.count, 1)
        guard case .changed(let omittedPayload) = omittedEvents[0] else {
            return XCTFail("Expected .changed event")
        }
        XCTAssertNil(omittedPayload.servers)
        XCTAssertEqual(omittedPayload.hostResources.hostName, "남두맥")

        let emptyFrame = """
        {
          "type":"host.resources.changed",
          "payload":{
            "hostResources":{
              "hostName":"남두맥",
              "cpuCores":10,
              "overloaded":false,
              "pressureKind":null,
              "diskLow":false,
              "waitingTasksCount":0,
              "sampledAt":"2026-12-26T09:02:00Z"
            },
            "servers":[]
          }
        }
        """
        let emptyEvents = HostResourcesRealtimeParser.parseEvents(from: Data(emptyFrame.utf8))
        XCTAssertEqual(emptyEvents.count, 1)
        guard case .changed(let emptyPayload) = emptyEvents[0] else {
            return XCTFail("Expected .changed event")
        }
        XCTAssertEqual(emptyPayload.servers, [])
    }

    func testFormatterHandlesKoreanParticlesNullOmissionDiskSuffixAndSorting() {
        XCTAssertEqual(HostResourcesFormatter.koreanSubjectParticle("맥북"), "이")
        XCTAssertEqual(HostResourcesFormatter.koreanSubjectParticle("서재"), "가")
        XCTAssertEqual(HostResourcesFormatter.koreanSubjectParticle("Mac"), "가")

        let diskFallback = HostResourcesSnapshot(
            hostName: nil,
            cpuCores: 8,
            cpuBusyRatio: nil,
            overloaded: true,
            pressureKind: nil,
            diskFreeBytes: 1_000_000_000,
            diskLow: true,
            waitingTasksCount: 0,
            sampledAt: "2026-12-26T09:00:00Z"
        )
        let diskAlert = HostResourcesFormatter.formatPressureAlert(diskFallback, compact: false)
        XCTAssertEqual(diskAlert?.kind, .disk)
        XCTAssertEqual(diskAlert?.title, "저장 공간이 부족해요")
        XCTAssertEqual(diskAlert?.metrics, "남은 공간 1 GB · 빌드가 멈출 수 있어요")

        let cpuExplicit = HostResourcesSnapshot(
            hostName: nil,
            cpuCores: 8,
            cpuBusyRatio: nil,
            overloaded: true,
            pressureKind: "cpu",
            diskFreeBytes: 1_000_000_000,
            diskLow: true,
            waitingTasksCount: 0,
            sampledAt: "2026-12-26T09:00:00Z"
        )
        let cpuAlert = HostResourcesFormatter.formatPressureAlert(cpuExplicit, compact: false)
        XCTAssertEqual(cpuAlert?.kind, .cpu)
        XCTAssertEqual(cpuAlert?.title, "컴퓨터가 바빠요")
        XCTAssertEqual(cpuAlert?.reason, "작업이 평소보다 느릴 수 있어요")
        XCTAssertEqual(cpuAlert?.metrics, "남은 공간 1 GB")

        let memorySnapshot = HostResourcesSnapshot(
            cpuCores: 8,
            pressureKind: "memory",
            memoryTotalBytes: 32 * 1024 * 1024 * 1024,
            memoryUsedBytes: Int64(29.4 * 1024 * 1024 * 1024),
            diskFreeBytes: 4_200_000_000,
            diskLow: true,
            sampledAt: "2026-12-26T09:00:00Z"
        )
        let memAlert = HostResourcesFormatter.formatPressureAlert(memorySnapshot, compact: true)
        XCTAssertEqual(memAlert?.title, "메모리가 거의 다 찼어요")
        XCTAssertEqual(memAlert?.metrics, "29.4 / 32 GB 사용 중 · 남은 공간 4.2 GB")

        let servers = [
            HostLocalServer(port: 8080, host: "localhost", url: "http://localhost:8080", label: "host-srv", source: "host"),
            HostLocalServer(port: 9000, host: "localhost", url: "http://localhost:9000", label: "sccache", source: "agent"),
            HostLocalServer(port: 3001, host: "localhost", url: "http://localhost:3001", label: "other", source: "project", projectId: "p2"),
            HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "web", source: "project", projectId: "p1"),
            HostLocalServer(port: 3000, host: "localhost", url: "http://localhost:3000", label: "api", source: "project", projectId: "p1")
        ]
        let filtered = HostResourcesFormatter.sortAndFilterServers(servers, currentProjectId: "p1", mobileOnly: true)
        XCTAssertEqual(filtered.map(\.port), [3000, 5173, 3001])
        XCTAssertTrue(filtered.allSatisfy { $0.source == "project" })
    }

    func testReducerHandlesOmissionOutOfOrderStalenessOfflineReconnectAndDeckPersistence() {
        let reducer = HostResourcesReducer()
        let t0 = Date(timeIntervalSince1970: 1_766_739_600)
        let p1Server = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        let initialSnapshot = HostResourcesSnapshot(
            hostName: "스튜디오",
            cpuCores: 12,
            cpuBusyRatio: 0.91,
            overloaded: true,
            pressureKind: "cpu",
            waitingTasksCount: 2,
            sampledAt: "2026-12-26T09:00:10Z"
        )

        var state = reducer.reduce(
            state: HostResourcesState(hostId: "host-a"),
            intent: .statusLoaded(hostId: "host-a", resources: initialSnapshot, servers: [p1Server], receivedAt: t0)
        ).state
        XCTAssertEqual(state.servers, [p1Server])
        XCTAssertTrue(state.serversLoaded)
        XCTAssertEqual(state.deckEntries(now: t0).first?.priority, .critical)

        let olderSnapshot = HostResourcesSnapshot(
            hostName: "오래된것",
            cpuCores: 12,
            overloaded: false,
            pressureKind: nil,
            sampledAt: "2026-12-26T09:00:05Z"
        )
        state = reducer.reduce(
            state: state,
            intent: .realtimeChanged(hostId: "host-a", payload: HostResourcesChangedPayload(hostResources: olderSnapshot, servers: []), receivedAt: t0.addingTimeInterval(5))
        ).state
        XCTAssertEqual(state.hostResources?.hostName, "스튜디오")
        XCTAssertEqual(state.servers, [p1Server])

        let omittedSnapshot = HostResourcesSnapshot(
            hostName: "스튜디오",
            cpuCores: 12,
            cpuBusyRatio: 0.95,
            overloaded: true,
            pressureKind: "cpu",
            waitingTasksCount: 3,
            sampledAt: "2026-12-26T09:00:20Z"
        )
        state = reducer.reduce(
            state: state,
            intent: .realtimeChanged(hostId: "host-a", payload: HostResourcesChangedPayload(hostResources: omittedSnapshot, servers: nil), receivedAt: t0.addingTimeInterval(10))
        ).state
        XCTAssertEqual(state.servers, [p1Server])
        XCTAssertEqual(state.hostResources?.waitingTasksCount, 3)

        let staleResult = reducer.reduce(state: state, intent: .checkStaleness(now: t0.addingTimeInterval(45)))
        XCTAssertTrue(staleResult.state.isStale(now: t0.addingTimeInterval(45)))
        XCTAssertEqual(staleResult.effects, [.fetchStatus])

        state = reducer.reduce(state: state, intent: .openSheet).state
        XCTAssertTrue(state.isSheetOpen)
        state = reducer.reduce(state: state, intent: .closeSheet).state
        XCTAssertFalse(state.isSheetOpen)
        XCTAssertEqual(state.deckEntries(now: t0.addingTimeInterval(12)).count, 1)

        state = reducer.reduce(state: reducer.reduce(state: state, intent: .openSheet).state, intent: .setOffline(true)).state
        XCTAssertTrue(state.isOffline)
        XCTAssertFalse(state.isSheetOpen)
        XCTAssertTrue(state.deckEntries(now: t0.addingTimeInterval(12)).isEmpty)

        let reconnectResult = reducer.reduce(state: state, intent: .reconnected)
        XCTAssertFalse(reconnectResult.state.isOffline)
        XCTAssertEqual(reconnectResult.effects, [.fetchStatus])

        let clearedSnapshot = HostResourcesSnapshot(
            hostName: "스튜디오",
            cpuCores: 12,
            overloaded: false,
            pressureKind: nil,
            sampledAt: "2026-12-26T09:00:30Z"
        )
        state = reducer.reduce(
            state: reconnectResult.state,
            intent: .realtimeChanged(hostId: "host-a", payload: HostResourcesChangedPayload(hostResources: clearedSnapshot, servers: []), receivedAt: t0.addingTimeInterval(20))
        ).state
        XCTAssertEqual(state.servers, [])
        XCTAssertTrue(state.serversLoaded)

        state = reducer.reduce(state: state, intent: .syncActiveHost(hostId: "host-b")).state
        XCTAssertEqual(state.hostId, "host-b")
        XCTAssertNil(state.hostResources)
        XCTAssertEqual(state.servers, [])
        XCTAssertFalse(state.serversLoaded)
    }

    func testStatusLoadedOmittedServersPreservesPreviousListAndEmptyArrayClears() {
        let reducer = HostResourcesReducer()
        let p1Server = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        let s1 = HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: true, pressureKind: "cpu", sampledAt: "2026-12-26T09:00:00Z")
        var state = reducer.reduce(
            state: HostResourcesState(hostId: "host-a"),
            intent: .statusLoaded(hostId: "host-a", resources: s1, servers: [p1Server])
        ).state
        XCTAssertEqual(state.servers, [p1Server])
        XCTAssertTrue(state.serversLoaded)

        let s2 = HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: false, pressureKind: nil, sampledAt: "2026-12-26T09:00:10Z")
        state = reducer.reduce(
            state: state,
            intent: .statusLoaded(hostId: "host-a", resources: s2, servers: nil)
        ).state
        XCTAssertEqual(state.servers, [p1Server])
        XCTAssertTrue(state.serversLoaded)
        XCTAssertNil(state.activePressureKind)

        let s3 = HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: false, pressureKind: nil, sampledAt: "2026-12-26T09:00:20Z")
        state = reducer.reduce(
            state: state,
            intent: .statusLoaded(hostId: "host-a", resources: s3, servers: [])
        ).state
        XCTAssertEqual(state.servers, [])
        XCTAssertTrue(state.serversLoaded)
    }

    @MainActor
    func testPressureSnoozeNeverHidesDiskAndEndsOnKindChangeCalmOrExpiry() throws {
        let suite = "host-pressure-snooze-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let snoozes = HostPressureSnoozeStore(defaults: defaults)
        let t0 = Date(timeIntervalSince1970: 1_766_739_600)
        let store = HostResourcesStore(
            initialState: HostResourcesState(hostId: "host-a"),
            reducer: HostResourcesReducer()
        ) { effect, _ in
            if case .saveSnooze(let hostId, let snooze) = effect { snoozes.save(snooze, hostId: hostId) }
        }
        func sample(_ kind: HostPressureKind?, diskLow: Bool = false, at seconds: TimeInterval) {
            let resources = HostResourcesSnapshot(cpuCores: 8, overloaded: kind != nil, pressureKind: kind?.rawValue, diskLow: diskLow)
            store.send(.statusLoaded(hostId: "host-a", resources: resources, servers: nil, receivedAt: t0.addingTimeInterval(seconds)))
        }
        func shown(_ seconds: TimeInterval) -> HostPressureKind? {
            store.state.deckEntries(now: t0.addingTimeInterval(seconds)).first?.kind
        }

        sample(.disk, at: 0)
        store.send(.snoozePressure(.untilCleared, now: t0))
        XCTAssertEqual(shown(0), .disk)

        sample(.cpu, at: 1)
        store.send(.snoozePressure(.untilCleared, now: t0.addingTimeInterval(1)))
        XCTAssertNil(shown(1))
        XCTAssertEqual(snoozes.load(hostId: "host-a")?.kind, .cpu)
        XCTAssertNil(snoozes.load(hostId: "host-b"))
        sample(.cpu, diskLow: true, at: 2)
        XCTAssertEqual(shown(2), .disk)

        sample(nil, at: 10)
        sample(.cpu, at: 189)
        XCTAssertNil(shown(189))
        sample(nil, at: 190)
        sample(.cpu, at: 370)
        XCTAssertEqual(shown(370), .cpu)
        XCTAssertNil(snoozes.load(hostId: "host-a"))

        store.send(.snoozePressure(.untilCleared, now: t0.addingTimeInterval(371)))
        sample(.memory, at: 372)
        XCTAssertEqual(shown(372), .memory)
        sample(.cpu, at: 373)
        XCTAssertEqual(shown(373), .cpu)

        store.send(.snoozePressure(.oneHour, now: t0.addingTimeInterval(400)))
        XCTAssertNil(shown(3_999))
        XCTAssertEqual(shown(4_000), .cpu)
    }

    func testHostLinkWaitsBeforeFailingAndRecoversOnlyOnConfirmedContact() {
        let t0 = Date(timeIntervalSince1970: 1_766_739_600)
        var link = HostLinkState()
        link.confirm(at: t0)
        link.lose(at: t0.addingTimeInterval(10))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(11)), .connected)
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(12)), .reconnecting)
        link.lose(at: t0.addingTimeInterval(39))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(40)), .failed)
        XCTAssertEqual(link.lastConfirmedAt, t0)

        link.retry(at: t0.addingTimeInterval(41))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(41)), .reconnecting)
        link.confirm(at: t0.addingTimeInterval(42))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(42)), .connected)

        link.networkChanged(isOnline: false, at: t0.addingTimeInterval(50))
        link.confirm(at: t0.addingTimeInterval(51))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(51)), .failed)
        link.networkChanged(isOnline: true, at: t0.addingTimeInterval(60))
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(60)), .reconnecting)

        let originalLostAt = link.lostAt
        link.resume(at: t0.addingTimeInterval(85))
        XCTAssertEqual(link.lostAt, originalLostAt)
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(85)), .reconnecting)
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(114)), .reconnecting)
        XCTAssertEqual(link.phase(at: t0.addingTimeInterval(115)), .failed)
    }

    #if os(macOS)
    @MainActor
    func testHostResourcesSheetMatchesVisiblePressureKindWhenSnoozed() throws {
        let now = Date(timeIntervalSince1970: 1_766_739_600)
        let snooze = HostPressureSnooze(kind: .cpu, choice: .oneHour, now: now)
        let cpuOnly = HostResourcesState(
            hostId: "host-a",
            hostResources: HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: true, pressureKind: "cpu", diskLow: false),
            pressureSnooze: snooze
        )
        let hiddenScreen = HostedScreen(
            HostResourcesSheetView(
                state: cpuOnly,
                currentProjectId: nil,
                now: now,
                onSnooze: { _ in },
                onShowAgain: {},
                onClose: {}
            )
        )
        defer { hiddenScreen.close() }
        XCTAssertNil(hiddenScreen.element("host-resource-detail-note"))
        XCTAssertNotNil(hiddenScreen.element("host-pressure-snooze-clear"))

        let withDisk = HostResourcesState(
            hostId: "host-a",
            hostResources: HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: true, pressureKind: "cpu", diskFreeBytes: 4_200_000_000, diskLow: true),
            pressureSnooze: snooze
        )
        let diskScreen = HostedScreen(
            HostResourcesSheetView(
                state: withDisk,
                currentProjectId: nil,
                now: now,
                onSnooze: { _ in },
                onShowAgain: {},
                onClose: {}
            )
        )
        defer { diskScreen.close() }
        XCTAssertTrue(diskScreen.shows("저장 공간이 부족해요"))
        XCTAssertNil(diskScreen.element("host-pressure-snooze-untilCleared"))
    }
    #endif

    func testCurrentHostProjectIdFollowsSelectedTabPath() {
        let homeSession = AppRoute.projectSession(projectId: "proj-home", sessionId: "s-home", projectName: "Home", initialTitle: "Home")
        let oldProjectsSession = AppRoute.projectSession(projectId: "proj-old", sessionId: "s-old", projectName: "Old", initialTitle: "Old")
        let confirmWork = AppRoute.projectWork(projectId: "proj-confirm")
        let botNewSession = AppRoute.newProjectSession(projectId: "proj-bot", projectName: "Bot")

        XCTAssertEqual(
            HostResourcesScopeResolver.currentProjectId(
                selectedTab: .home,
                homePath: [homeSession],
                confirmationsPath: [confirmWork],
                projectsPath: [oldProjectsSession],
                botsPath: [botNewSession],
                projectDetailId: "proj-detail"
            ),
            "proj-home"
        )
        XCTAssertEqual(
            HostResourcesScopeResolver.currentProjectId(
                selectedTab: .home,
                homePath: [],
                confirmationsPath: [confirmWork],
                projectsPath: [oldProjectsSession],
                botsPath: [],
                projectDetailId: "proj-detail"
            ),
            nil
        )
        XCTAssertEqual(
            HostResourcesScopeResolver.currentProjectId(
                selectedTab: .confirmations,
                homePath: [homeSession],
                confirmationsPath: [confirmWork],
                projectsPath: [oldProjectsSession],
                botsPath: [],
                projectDetailId: "proj-detail"
            ),
            "proj-confirm"
        )
        XCTAssertEqual(
            HostResourcesScopeResolver.currentProjectId(
                selectedTab: .bots,
                homePath: [homeSession],
                confirmationsPath: [],
                projectsPath: [oldProjectsSession],
                botsPath: [botNewSession],
                projectDetailId: "proj-detail"
            ),
            "proj-bot"
        )
        XCTAssertEqual(
            HostResourcesScopeResolver.currentProjectId(
                selectedTab: .projects,
                homePath: [homeSession],
                confirmationsPath: [],
                projectsPath: [],
                botsPath: [],
                projectDetailId: "proj-detail"
            ),
            "proj-detail"
        )
    }

    func testUnauthorizedClearsResourcesServersAndClosesSheet() {
        let reducer = HostResourcesReducer()
        let p1Server = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        let snapshot = HostResourcesSnapshot(hostName: "맥", cpuCores: 8, overloaded: true, pressureKind: "cpu", sampledAt: "2026-12-26T09:00:00Z")
        let populated = HostResourcesState(
            hostId: "host-a",
            hostResources: snapshot,
            servers: [p1Server],
            serversLoaded: true,
            isOffline: false,
            isSheetOpen: true
        )
        let cleared = reducer.reduce(state: populated, intent: .unauthorized).state
        XCTAssertNil(cleared.hostId)
        XCTAssertNil(cleared.hostResources)
        XCTAssertEqual(cleared.servers, [])
        XCTAssertFalse(cleared.serversLoaded)
        XCTAssertFalse(cleared.isSheetOpen)
    }
}
