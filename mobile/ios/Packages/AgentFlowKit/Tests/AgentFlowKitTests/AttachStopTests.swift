@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class AttachStopRefusalURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var status = 401

    static func respond(status: Int) {
        lock.lock()
        self.status = status
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let status = Self.status
        Self.lock.unlock()
        guard let url = request.url,
              let response = HTTPURLResponse(url: url, statusCode: status, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "application/json"]) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Data("{}".utf8))
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}

final class AttachStopTests: XCTestCase {
    private func decode(_ json: String) throws -> AttachStopSnapshot {
        try JSONDecoder().decode(AttachStopSnapshot.self, from: Data(json.utf8))
    }

    private func stop(_ code: String, count: Int? = nil, until: Date? = nil) -> AttachStop {
        AttachStop(projectId: "p", cardKey: "c", runId: "r", title: "t", code: code, count: count, until: until)
    }

    func testBlockedEntriesOfTheSelectedProjectBecomeStopsWithTheCardTitle() throws {
        let snapshot = try decode("""
        {"af":{"projects":[{"id":"p","cards":[
          {"key":"card:one","origin":"card:one","run":"r1","title":"첫 작업","provider":"local-llm"},
          {"key":"two","origin":"card:two-origin","run":"r2","title":"둘째 작업"},
          {"key":"three","origin":null,"run":"r3","title":"셋째 작업"},
          {"key":"card:four","origin":"card:four","run":"r4","title":null}
        ]},{"id":"q","cards":[]}],
        "attach":{"running":true,"host_id":"h","reason":null,"active_runs":[],"blocked":[
          {"project":"p","card":"card:one","run":"r1","code":"needs_interactive_session","until":null,"count":null,"inbox_id":null},
          {"project":"p","card":"two-origin","run":"r2","code":"unsupported","until":null,"count":null,"inbox_id":null},
          {"project":"p","card":"other-key","run":"r3","code":"no_scope","until":null,"count":null,"inbox_id":null},
          {"project":"p","card":"card:four","run":null,"code":"backed_off","until":"2026-12-23T01:02:03.456+00:00","count":3,"inbox_id":"af:p:card:four:attach_failed"},
          {"project":"q","card":"card:elsewhere","run":"r9","code":"stalled","until":null,"count":5,"inbox_id":null}
        ]}}}
        """)
        let stops = snapshot.stops(projectId: "p")
        XCTAssertEqual(stops.map(\.title), ["첫 작업", "둘째 작업", "셋째 작업", "card:four"])
        XCTAssertEqual(stops.map(\.code), ["needs_interactive_session", "unsupported", "no_scope", "backed_off"])
        XCTAssertEqual(stops.last?.count, 3)
        XCTAssertNotNil(stops.last?.until)
        XCTAssertNil(stops.first?.until)
        XCTAssertEqual(Set(stops.map(\.id)).count, 4)
    }

    func testEveryServerCodeAndAnUnknownOneShowAReasonAndANextStep() throws {
        let utc = try XCTUnwrap(TimeZone(identifier: "UTC"))
        let reasons = [
            "no_scope": "격리 설정 없이 시작한 작업이라 AI가 이어서 하지 못해요.",
            "unsupported": "이 프로바이더는 작업을 자동으로 이어서 하지 못해요.",
            "needs_interactive_session": "지금 권한으로는 AI가 혼자 이어서 하지 못해요.",
            "provider_not_locked": "이 프로바이더의 실행 파일을 확인하지 못해 시작하지 못했어요.",
            "brand_new_code": "붙이지 못함"
        ]
        for (code, reason) in reasons {
            XCTAssertEqual(stop(code).reasonText(timeZone: utc), reason, code)
            XCTAssertFalse(stop(code).nextStepText.isEmpty, code)
        }
        XCTAssertEqual(
            stop("needs_interactive_session").nextStepText,
            "컴퓨터에서 직접 이어서 하거나, 작업을 맡긴 프로젝트나 봇의 권한을 확인해 주세요. 바꾼 권한은 새로 시작한 작업부터 적용돼요."
        )
        XCTAssertEqual(
            stop("backed_off", count: 3, until: Date(timeIntervalSince1970: 3_720)).reasonText(timeZone: utc),
            "시작하자마자 꺼지는 일이 되풀이돼 잠시 쉬고 있어요 · 3회 · 01:02에 다시 시도"
        )
        XCTAssertEqual(stop("stalled", count: 5).reasonText(), "진행이 없어서 멈췄어요 · 5턴")
        XCTAssertEqual(stop("stalled").reasonText(), "진행이 없어서 멈췄어요")
    }

    func testSnapshotWithoutAfOrAttachHasNoStops() throws {
        for json in ["{}", "{\"af\":null}", "{\"af\":{}}", "{\"af\":{\"projects\":[],\"attach\":{\"blocked\":[]}}}"] {
            XCTAssertTrue(try decode(json).stops(projectId: "p").isEmpty, json)
        }
    }

    func testStopsAreOnlyShownForTheProjectAndConnectionTheyWereReadFor() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:1"))
        let first = RemoteHostProfile(id: "a", label: "a", baseURL: url, scope: .standard)
        let second = RemoteHostProfile(id: "b", label: "b", baseURL: url, scope: .readonly)
        let scope = DirectoryScope(ConnectionState(profiles: [first], activeProfileId: first.id))
        let otherScope = DirectoryScope(ConnectionState(profiles: [second], activeProfileId: second.id))
        let request = AttachStopRequest(scope: scope, projectID: "p", active: true, reloading: false)
        var state = AttachStopState()

        state.begin(request)
        state.finish([stop("unsupported")], for: request)
        XCTAssertEqual(state.visible(projectID: "p", scope: scope).count, 1)
        XCTAssertTrue(state.visible(projectID: "q", scope: scope).isEmpty)
        XCTAssertTrue(state.visible(projectID: "p", scope: otherScope).isEmpty)

        let reloading = AttachStopRequest(scope: scope, projectID: "p", active: true, reloading: true)
        state.begin(reloading)
        XCTAssertEqual(state.visible(projectID: "p", scope: scope).count, 1)

        let next = AttachStopRequest(scope: scope, projectID: "q", active: true, reloading: false)
        state.begin(next)
        state.finish([stop("unsupported")], for: request)
        XCTAssertTrue(state.visible(projectID: "q", scope: scope).isEmpty)
        state.finish(nil, for: next)
        XCTAssertTrue(state.hasFailed(projectID: "q", scope: scope))
        XCTAssertFalse(state.hasFailed(projectID: "p", scope: scope))
    }

    func testAnExpiredConnectionIsNotReadSoNoFailureIsShown() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:1"))
        let host = RemoteHostProfile(id: "a", label: "a", baseURL: url, scope: .standard)
        var connection = ConnectionState(profiles: [host], activeProfileId: host.id)
        func request(active: Bool = true, reloading: Bool = false) -> AttachStopRequest {
            AttachStopRequest(scope: DirectoryScope(connection), projectID: "p", active: active, reloading: reloading)
        }

        XCTAssertTrue(request().canRead)
        XCTAssertFalse(request(active: false).canRead)
        XCTAssertFalse(request(reloading: true).canRead)
        connection.requiresRepair = true
        XCTAssertFalse(request().canRead)
    }

    func testOnlyAnExpiredLoginAsksToSignInAgain() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [AttachStopRefusalURLProtocol.self]
        let api = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profiles = RemoteProfileStore(tokenStore: InMemoryTokenStore(), apiClient: api)
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let host = RemoteHostProfile(id: "a", label: "a", baseURL: url, scope: .standard)
        try await profiles.saveProfile(host, bearerToken: "tok")
        _ = try await profiles.selectProfile(id: host.id)
        let client = WorkspaceClient(api: api, profiles: profiles, host: host)
        let request = AttachStopRequest(
            scope: DirectoryScope(ConnectionState(profiles: [host], activeProfileId: host.id)),
            projectID: "p",
            active: true,
            reloading: false
        )

        AttachStopRefusalURLProtocol.respond(status: 401)
        let expired = await AttachStopReader.read(request, client: client)
        XCTAssertNil(expired.stops)
        XCTAssertTrue(expired.unauthorized)

        AttachStopRefusalURLProtocol.respond(status: 500)
        let broken = await AttachStopReader.read(request, client: client)
        XCTAssertNil(broken.stops)
        XCTAssertFalse(broken.unauthorized)
    }

    func testNothingStoppedIsOnlySaidAfterTheAnswerArrives() throws {
        let url = try XCTUnwrap(URL(string: "http://127.0.0.1:1"))
        let host = RemoteHostProfile(id: "a", label: "a", baseURL: url, scope: .standard)
        let scope = DirectoryScope(ConnectionState(profiles: [host], activeProfileId: host.id))
        let request = AttachStopRequest(scope: scope, projectID: "p", active: true, reloading: false)
        var state = AttachStopState()

        XCTAssertFalse(state.hasNone(projectID: "p", scope: scope))
        state.begin(request)
        XCTAssertFalse(state.hasNone(projectID: "p", scope: scope))
        state.finish(nil, for: request)
        XCTAssertFalse(state.hasNone(projectID: "p", scope: scope))
        state.finish([stop("stalled")], for: request)
        XCTAssertFalse(state.hasNone(projectID: "p", scope: scope))
        state.finish([], for: request)
        XCTAssertTrue(state.hasNone(projectID: "p", scope: scope))
        XCTAssertFalse(state.hasNone(projectID: "q", scope: scope))
    }

    func testBoardClearsAttachStopsWhenApprovalAccessChanges() {
        let reducer = BoardReducer()
        let entry = stop("stalled", count: 2)
        let loaded = reducer.reduce(
            state: BoardState(),
            intent: .loaded(BoardSnapshot(cards: [], attachStopsByProject: ["p": [entry]]))
        )
        XCTAssertEqual(loaded.state.attachStopsByProject["p"], [entry])

        let cleared = reducer.reduce(state: loaded.state, intent: .approvalAccessLost(nil))
        XCTAssertTrue(cleared.state.attachStopsByProject.isEmpty)
    }
}
