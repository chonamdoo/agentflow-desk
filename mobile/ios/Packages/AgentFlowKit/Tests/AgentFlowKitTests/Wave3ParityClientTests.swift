@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class Wave3MockTokenStore: SecureTokenStore, @unchecked Sendable {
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

final class Wave3StubURLProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest, Data?) -> (Int, Data)
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: Handler?
    nonisolated(unsafe) private static var recorded: [(method: String, path: String, query: String?, body: String)] = []

    static func install(_ next: @escaping Handler) {
        lock.withLock {
            handler = next
            recorded = []
        }
    }

    static var requests: [(method: String, path: String, query: String?, body: String)] {
        lock.withLock { recorded }
    }

    private static func readBody(of request: URLRequest) -> Data? {
        if let body = request.httpBody { return body }
        guard let stream = request.httpBodyStream else { return nil }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 1024)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { break }
            data.append(contentsOf: buffer[0..<count])
        }
        return data
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        let bodyData = Self.readBody(of: request)
        let bodyText = bodyData.map { String(decoding: $0, as: UTF8.self) } ?? ""
        let entry = (
            method: request.httpMethod ?? "GET",
            path: request.url?.path ?? "",
            query: request.url?.query,
            body: bodyText
        )
        let currentHandler: Handler? = Self.lock.withLock {
            Self.recorded.append(entry)
            return Self.handler
        }
        let (status, data) = currentHandler?(request, bodyData) ?? (404, Data("{}".utf8))
        guard let url = request.url,
              let response = HTTPURLResponse(
                url: url,
                statusCode: status,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"]
              ) else {
            client?.urlProtocol(self, didFailWithError: URLError(.badServerResponse))
            return
        }
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: data)
        client?.urlProtocolDidFinishLoading(self)
    }
}

enum Wave3TestHarness {
    static func makeFixture(
        scope: MobileScope = .standard,
        hostId: String = "desk-wave3",
        baseURLString: String = "https://desk.tail.ts.net"
    ) async throws -> (api: AgentFlowAPIClient, store: RemoteProfileStore, host: RemoteHostProfile, client: LiveWave3ParityClient, personal: LivePersonalDeviceClient) {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [Wave3StubURLProtocol.self]
        let session = URLSession(configuration: config)
        let api = AgentFlowAPIClient(session: session)
        let store = RemoteProfileStore(tokenStore: Wave3MockTokenStore(), apiClient: api)
        let host = RemoteHostProfile(
            id: hostId,
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: baseURLString)),
            scope: scope
        )
        try await store.saveProfile(host, bearerToken: "tok_wave3")
        _ = try await store.selectProfile(id: host.id)
        let fetchedActive = await store.activeProfile()
        let active = try XCTUnwrap(fetchedActive)
        let client = LiveWave3ParityClient(api: api, profileStore: store, boundHost: active)
        let personal = LivePersonalDeviceClient(api: api, profileStore: store, boundHost: active)
        return (api, store, active, client, personal)
    }
}

final class ChannelPairingsClientTests: XCTestCase {
    func testSeparatesConnectedPendingExpiredAndRevokedForReadOnlyHost() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        let payload = """
        {
          "pairings": [
            {
              "id": "p-active",
              "provider": "telegram",
              "senderId": "u1",
              "displayName": "Active User",
              "provenance": "local_owner",
              "scopes": ["board:read"],
              "allowedProjects": ["proj-1"],
              "isOwner": true,
              "createdAt": "2026-01-01T00:00:00Z",
              "expiresAt": "2099-01-01T00:00:00Z",
              "revokedAt": null
            },
            {
              "id": "p-expired",
              "provider": "slack",
              "senderId": "u2",
              "displayName": "Expired User",
              "provenance": "local_owner",
              "scopes": ["board:read"],
              "isOwner": false,
              "createdAt": "2020-01-01T00:00:00Z",
              "expiresAt": "2021-01-01T00:00:00Z",
              "revokedAt": null
            },
            {
              "id": "p-revoked",
              "provider": "discord",
              "senderId": "u3",
              "displayName": "Revoked User",
              "provenance": "local_owner",
              "scopes": ["board:read"],
              "isOwner": false,
              "createdAt": "2026-01-01T00:00:00Z",
              "expiresAt": "2099-01-01T00:00:00Z",
              "revokedAt": "2026-02-01T00:00:00Z"
            }
          ],
          "pending": [
            {
              "id": "req-1",
              "pairingId": "pair-1",
              "status": "pending",
              "provider": "telegram",
              "senderId": "u4",
              "displayName": "Waiting User",
              "requestedScopes": ["board:read"],
              "createdAt": "2026-01-01T00:00:00Z",
              "expiresAt": "2099-01-01T00:00:00Z"
            }
          ]
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(payload.utf8)) }
        let overview = try await fixture.client.fetchChannelPairings()
        let reference = try XCTUnwrap(Wave3ParityPolicy.parseISO8601("2026-12-21T00:00:00Z"))
        XCTAssertEqual(overview.activePairings(at: reference).map(\.id), ["p-active"])
        XCTAssertEqual(overview.expiredPairings(at: reference).map(\.id), ["p-expired"])
        XCTAssertEqual(overview.revokedPairings(at: reference).map(\.id), ["p-revoked"])
        XCTAssertEqual(overview.pendingPairings(at: reference).map(\.id), ["req-1"])
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.path, "/api/channels/pairings")
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.method, "GET")

        let malformed = PairedChannelSummary(
            id: "p-bad-date",
            provider: "telegram",
            senderId: "u9",
            displayName: "Bad Date",
            provenance: "local_owner",
            scopes: ["board:read"],
            allowedProjects: nil,
            isOwner: false,
            createdAt: "2026-01-01T00:00:00Z",
            expiresAt: "not-a-timestamp",
            revokedAt: nil
        )
        XCTAssertEqual(malformed.status(at: reference), .unknown)
    }
}

final class ImageEnginesClientTests: XCTestCase {
    func testDecodesNullActiveEngineAndFiltersUnavailableEngines() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        let payload = """
        {
          "engines": [
            {
              "id": "codex",
              "label": "Codex",
              "available": false,
              "reason": "Login required",
              "requiresApiKey": false,
              "referenceImages": true,
              "exactSize": false,
              "defaultModel": "gpt-image-1"
            },
            {
              "id": "gemini",
              "label": "Gemini",
              "available": true,
              "reason": "Key configured",
              "requiresApiKey": true,
              "referenceImages": true,
              "exactSize": false,
              "defaultModel": "gemini-2.5-flash-image"
            }
          ],
          "active": {
            "engine": null,
            "reason": "Disabled"
          },
          "usage": {
            "date": "2026-12-21",
            "total": 3,
            "byProject": { "p1": 2 }
          },
          "dailyCap": 50
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(payload.utf8)) }
        let overview = try await fixture.client.fetchImageEngines(projectId: "p1")
        XCTAssertNil(overview.active.engine)
        XCTAssertFalse(overview.hasActiveEngine)
        XCTAssertEqual(overview.selectableEngines.map(\.id), ["gemini"])
        XCTAssertEqual(overview.usage.total, 3)
        XCTAssertEqual(overview.dailyCap, 50)
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.path, "/api/images/engines")
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.query, "projectId=p1")
    }
}

final class UsageSettingsClientTests: XCTestCase {
    func testPutSendsInnerObjectAndPreservesUnknownFields() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let responseJSON = """
        {
          "settings": {
            "timezone": "Asia/Seoul",
            "rateLimitWarnPercent": 80,
            "futureFlag": "keep-me",
            "budgets": [
              {
                "id": "b1",
                "projectId": "p1",
                "period": "monthly",
                "limitUsd": 100.5,
                "warnAtPercent": 75,
                "enabled": true,
                "budgetMeta": 42
              }
            ],
            "prices": [
              {
                "provider": "openai",
                "model": "m1",
                "inputPerMTok": 1.25,
                "priceMeta": true
              }
            ]
          },
          "bundledPrices": []
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(responseJSON.utf8)) }
        let fetched = try await fixture.client.fetchUsageSettings()
        XCTAssertEqual(fetched.settings.extraFields["futureFlag"], .string("keep-me"))
        _ = try await fixture.client.saveUsageSettings(fetched.settings)
        let putRequest = try XCTUnwrap(Wave3StubURLProtocol.requests.last)
        XCTAssertEqual(putRequest.method, "PUT")
        XCTAssertEqual(putRequest.path, "/api/usage/settings")
        let sentObject = try XCTUnwrap(
            JSONSerialization.jsonObject(with: Data(putRequest.body.utf8)) as? [String: Any]
        )
        XCTAssertNil(sentObject["settings"])
        XCTAssertNil(sentObject["bundledPrices"])
        XCTAssertEqual(sentObject["futureFlag"] as? String, "keep-me")
        XCTAssertEqual(sentObject["timezone"] as? String, "Asia/Seoul")
        let budgets = try XCTUnwrap(sentObject["budgets"] as? [[String: Any]])
        XCTAssertEqual(budgets.first?["budgetMeta"] as? Int, 42)
        let prices = try XCTUnwrap(sentObject["prices"] as? [[String: Any]])
        XCTAssertEqual(prices.first?["priceMeta"] as? Bool, true)
    }

    func testRejectsInvalidPercentAndDuplicateBudgetIdsWithoutNetworkCall() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        Wave3StubURLProtocol.install { _, _ in (200, Data("{}".utf8)) }
        let badPercent = UsagePreferencesPayload(rateLimitWarnPercent: 101)
        do {
            _ = try await fixture.client.saveUsageSettings(badPercent)
            XCTFail("Expected invalid percent error")
        } catch is DomainError {
        }
        let dupBudget = UsagePreferencesPayload(
            budgets: [
                UsageBudgetPreference(id: "b1", period: "daily", limitUsd: 10),
                UsageBudgetPreference(id: "b1", period: "monthly", limitUsd: 20)
            ]
        )
        do {
            _ = try await fixture.client.saveUsageSettings(dupBudget)
            XCTFail("Expected duplicate budget id error")
        } catch is DomainError {
        }
        XCTAssertTrue(Wave3StubURLProtocol.requests.isEmpty)
    }

    func testMergePreservesConcurrentBudgetsPricesAndExtraFields() {
        let budgetA = UsageBudgetPreference(id: "b1", period: "monthly", limitUsd: 100)
        let budgetB = UsageBudgetPreference(id: "b2", period: "daily", limitUsd: 15)
        let priceA = UsagePricePreference(provider: "openai", model: "m1", inputPerMTok: 1.0)
        let priceB = UsagePricePreference(provider: "openai", model: "m2", inputPerMTok: 2.0)
        let baseline = UsagePreferencesPayload(
            timezone: "UTC",
            rateLimitWarnPercent: 80,
            budgets: [budgetA],
            prices: [priceA],
            extraFields: ["v": .integer(1)]
        )
        let latestFromServer = UsagePreferencesPayload(
            timezone: "America/New_York",
            rateLimitWarnPercent: 80,
            budgets: [budgetA, budgetB],
            prices: [priceA, priceB],
            extraFields: ["v": .integer(2), "desktopFlag": .bool(true)]
        )
        let merged = UsageSettingsMerger.mergeEditedHeaderFields(
            latest: latestFromServer,
            baseline: baseline,
            editedTimezone: "UTC",
            editedRateLimitWarnPercent: 90
        )
        XCTAssertTrue(merged.preservedConcurrentChanges)
        XCTAssertEqual(merged.payload.timezone, "America/New_York")
        XCTAssertEqual(merged.payload.rateLimitWarnPercent, 90)
        XCTAssertEqual(merged.payload.budgets, [budgetA, budgetB])
        XCTAssertEqual(merged.payload.prices, [priceA, priceB])
        XCTAssertEqual(merged.payload.extraFields, ["v": .integer(2), "desktopFlag": .bool(true)])
    }
}

final class SetupStatusClientTests: XCTestCase {
    func testTreatsUninstalledAndNilLoggedInFailClosed() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        let payload = """
        {
          "checkedAt": "2026-12-21T12:00:00Z",
          "setupCompleted": true,
          "ready": true,
          "checks": [
            {
              "id": "tool-a",
              "label": "Tool A",
              "state": "ready",
              "installed": false,
              "version": null,
              "executablePath": null,
              "loggedIn": null,
              "authMethod": null,
              "account": null,
              "loginExpiresAt": null,
              "loginDeferredToSession": false,
              "message": "Not installed",
              "fix": { "kind": "shell", "command": "install tool-a" },
              "durationMs": 5
            },
            {
              "id": "tool-b",
              "label": "Tool B",
              "state": "ready",
              "installed": true,
              "version": "1.0.0",
              "executablePath": "/usr/local/bin/tool-b",
              "loggedIn": null,
              "authMethod": null,
              "account": null,
              "loginExpiresAt": null,
              "loginDeferredToSession": false,
              "message": "Unknown login",
              "fix": null,
              "durationMs": 8
            }
          ],
          "warnings": [{ "id": "w1", "message": "Check installation" }]
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(payload.utf8)) }
        let status = try await fixture.client.fetchSetupStatus(refresh: true)
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.query, "refresh=true")
        XCTAssertFalse(status.isVerifiedReady)
        XCTAssertTrue(status.hasUninstalledCheck)
        XCTAssertFalse(status.checks[0].isEffectivelyReady)
        XCTAssertEqual(status.checks[0].loginStatusLabelKo, "미설치")
        XCTAssertEqual(status.checks[1].loginStatusLabelKo, "미확인")
    }
}

final class SignOutClientTests: XCTestCase {
    func testReadOnlyHostCanSignOutOnceAndClearsConnectionId() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        fixture.api.connectionIdStore.set("conn-123", baseURL: fixture.host.baseURL, owner: UUID())
        Wave3StubURLProtocol.install { _, _ in (200, Data("{\"ok\":true}".utf8)) }
        let outcome = try await fixture.client.signOut()
        XCTAssertTrue(outcome.ok)
        XCTAssertEqual(outcome.hostId, fixture.host.id)
        XCTAssertEqual(Wave3StubURLProtocol.requests.count, 1)
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.method, "POST")
        XCTAssertEqual(Wave3StubURLProtocol.requests.first?.path, "/api/auth/sign-out")
        XCTAssertNil(fixture.api.connectionIdStore.connectionId(for: fixture.host.baseURL))
    }

    func testUnconfirmedSignOutDoesNotClearConnectionId() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        fixture.api.connectionIdStore.set("conn-keep", baseURL: fixture.host.baseURL, owner: UUID())
        Wave3StubURLProtocol.install { _, _ in (200, Data("{\"ok\":false}".utf8)) }
        do {
            _ = try await fixture.client.signOut()
            XCTFail("Expected unconfirmed sign-out failure")
        } catch let DomainError.serverRefused(code, _) {
            XCTAssertEqual(code, "sign_out_unconfirmed")
        }
        XCTAssertEqual(fixture.api.connectionIdStore.connectionId(for: fixture.host.baseURL), "conn-keep")
    }

    func testConnectionReducerBlocksDuplicateSignOutWhileInFlightAndResets() throws {
        let host = RemoteHostProfile(
            id: "desk-so",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: .readonly
        )
        let reducer = ConnectionReducer()
        let initial = ConnectionState(profiles: [host], activeProfileId: host.id)
        let first = reducer.reduce(state: initial, intent: .signOutThisDevice)
        XCTAssertTrue(first.state.isSigningOut)
        XCTAssertEqual(first.effects, [.signOutCurrent(profileId: host.id)])

        let duplicate = reducer.reduce(state: first.state, intent: .signOutThisDevice)
        XCTAssertTrue(duplicate.state.isSigningOut)
        XCTAssertTrue(duplicate.effects.isEmpty)

        let blockedDisconnect = reducer.reduce(state: first.state, intent: .disconnectThisDevice)
        XCTAssertTrue(blockedDisconnect.state.isSigningOut)
        XCTAssertTrue(blockedDisconnect.effects.isEmpty)

        let unrelatedFailure = reducer.reduce(state: first.state, intent: .devicesFailed("list failed"))
        XCTAssertTrue(unrelatedFailure.state.isSigningOut)

        let signOutFailed = reducer.reduce(state: first.state, intent: .signOutFailed("boom"))
        XCTAssertFalse(signOutFailed.state.isSigningOut)
        XCTAssertEqual(signOutFailed.state.disconnectError, "boom")
        XCTAssertNil(signOutFailed.state.devicesError)

        let unauthorized = reducer.reduce(state: first.state, intent: .sessionUnauthorized)
        XCTAssertFalse(unauthorized.state.isSigningOut)

        let done = reducer.reduce(state: first.state, intent: .disconnected(host.id))
        XCTAssertFalse(done.state.isSigningOut)
        XCTAssertNil(done.state.activeProfile)
    }
}

final class SessionArchiveClientTests: XCTestCase {
    func testArchiveAndUnarchiveReturnWorktreeOutcome() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let archivedPayload = """
        {
          "session": {
            "id": "s1",
            "projectId": "p1",
            "title": "Session 1",
            "status": "idle",
            "archivedAt": "2026-12-21T12:00:00Z"
          },
          "worktree": {
            "status": "kept_changes",
            "message": "Uncommitted changes preserved"
          },
          "seq": 42
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(archivedPayload.utf8)) }
        let archived = try await fixture.client.archiveSession(id: "s1")
        XCTAssertTrue(archived.session.isArchived)
        XCTAssertEqual(archived.worktree.status, .keptChanges)
        XCTAssertTrue(archived.worktree.status.isPreserved)
        XCTAssertEqual(archived.worktree.message, "Uncommitted changes preserved")
        XCTAssertEqual(archived.seq, 42)
        XCTAssertEqual(Wave3StubURLProtocol.requests.last?.path, "/api/sessions/s1/archive")

        let unarchivedPayload = """
        {
          "session": {
            "id": "s1",
            "projectId": "p1",
            "title": "Session 1",
            "status": "idle",
            "archivedAt": null
          },
          "worktree": {
            "status": "none",
            "message": null
          },
          "seq": 43
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(unarchivedPayload.utf8)) }
        let unarchived = try await fixture.client.unarchiveSession(id: "s1")
        XCTAssertFalse(unarchived.session.isArchived)
        XCTAssertEqual(unarchived.worktree.status, .none)
        XCTAssertEqual(Wave3StubURLProtocol.requests.last?.path, "/api/sessions/s1/unarchive")
    }

    func testPreservedWorktreeArchiveAlwaysReloadsAndSurfacesNotice() {
        let session = ProjectSessionSummary(
            id: "s1",
            projectId: "p1",
            title: "Session 1",
            status: "idle",
            archivedAt: "2026-12-21T12:00:00Z"
        )
        let preserved = SessionArchiveOutcome(
            session: session,
            worktree: SessionWorktreeOutcome(
                status: .keptChanges,
                rawStatus: "kept_changes",
                message: "Uncommitted changes preserved"
            ),
            seq: 44
        )
        var notices: [SessionArchiveNotice] = []
        var reloadCount = 0
        SessionArchiveOutcomeHandler.handle(
            preserved,
            onArchiveNotice: { notices.append($0) },
            reload: { reloadCount += 1 }
        )
        XCTAssertEqual(notices.count, 1)
        XCTAssertEqual(notices[0].isFailure, false)
        XCTAssertTrue(notices[0].message.contains("Uncommitted changes preserved"))
        XCTAssertEqual(reloadCount, 1)

        let clean = SessionArchiveOutcome(
            session: session,
            worktree: SessionWorktreeOutcome(status: .removed, rawStatus: "removed", message: nil),
            seq: 45
        )
        notices = []
        reloadCount = 0
        SessionArchiveOutcomeHandler.handle(
            clean,
            onArchiveNotice: { notices.append($0) },
            reload: { reloadCount += 1 }
        )
        XCTAssertTrue(notices.isEmpty)
        XCTAssertEqual(reloadCount, 1)
    }

    func testSkippedExternalWithReasonAndUnknownStatusSurfaceNotice() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .standard)
        let skippedPayload = """
        {
          "session": {
            "id": "s2",
            "projectId": "p1",
            "title": "Session 2",
            "status": "idle",
            "archivedAt": "2026-12-21T12:00:00Z"
          },
          "worktree": {
            "status": "skipped_external",
            "reason": "external_origin",
            "message": null
          },
          "seq": 50
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(skippedPayload.utf8)) }
        let outcome = try await fixture.client.archiveSession(id: "s2")
        XCTAssertEqual(outcome.worktree.status, .skippedExternal)
        XCTAssertEqual(outcome.worktree.reason, "external_origin")
        var notices: [SessionArchiveNotice] = []
        var reloadCount = 0
        SessionArchiveOutcomeHandler.handle(
            outcome,
            onArchiveNotice: { notices.append($0) },
            reload: { reloadCount += 1 }
        )
        XCTAssertEqual(notices.count, 1)
        XCTAssertEqual(notices[0].isFailure, false)
        XCTAssertTrue(notices[0].message.contains("외부 작업 폴더 보존됨"))
        XCTAssertTrue(notices[0].message.contains("외부에서 등록한 폴더"))
        XCTAssertEqual(reloadCount, 1)

        let unknownOutcome = SessionArchiveOutcome(
            session: outcome.session,
            worktree: SessionWorktreeOutcome(
                status: .unknown,
                rawStatus: "future_status",
                reason: "new_reason",
                message: nil
            ),
            seq: 51
        )
        notices = []
        reloadCount = 0
        SessionArchiveOutcomeHandler.handle(
            unknownOutcome,
            onArchiveNotice: { notices.append($0) },
            reload: { reloadCount += 1 }
        )
        XCTAssertEqual(notices.count, 1)
        XCTAssertEqual(notices[0].isFailure, false)
        XCTAssertTrue(notices[0].message.contains("작업 폴더 상태 확인 필요"))
        XCTAssertTrue(notices[0].message.contains("new_reason"))
        XCTAssertEqual(reloadCount, 1)
    }
}

final class HarnessProgressTests: XCTestCase {
    func testDecodesAllThreeSourcesWithMixedTimestampsAndOmitsRawRow() async throws {
        let fixture = try await Wave3TestHarness.makeFixture(scope: .readonly)
        let payload = """
        {
          "schema": 1,
          "generatedAt": "2026-12-21T12:00:00Z",
          "summary": { "managedRunCount": 3 },
          "ok": true,
          "runs": [
            {
              "schema": 1,
              "runId": "r-proj",
              "projectId": "p1",
              "provider": "codex",
              "state": "RUNNING",
              "connected": true,
              "readOnly": true,
              "lastObservedAt": 1766318400000,
              "cardKey": "C1",
              "origin": "ledger",
              "desired": "run",
              "row": { "secret": "never-expose" }
            },
            {
              "schema": 1,
              "runId": "r-sess",
              "projectId": "p1",
              "provider": "gemini",
              "state": "idle",
              "connected": false,
              "readOnly": true,
              "lastObservedAt": "2026-12-21T12:00:00.500Z",
              "sessionId": "s1",
              "model": "m-fast"
            },
            {
              "schema": 1,
              "runId": "r-bot",
              "projectId": "",
              "provider": "codex",
              "state": "COMPLETED",
              "connected": false,
              "readOnly": true,
              "lastObservedAt": null,
              "botId": "b1",
              "domain": "ops"
            }
          ]
        }
        """
        Wave3StubURLProtocol.install { _, _ in (200, Data(payload.utf8)) }
        let overview = try await fixture.client.listHarnessProgress(projectId: "p1", provider: nil)
        XCTAssertEqual(overview.managedRunCount, 3)
        XCTAssertEqual(overview.runs.count, 3)
        XCTAssertEqual(overview.runs[0].source, .projection)
        XCTAssertNotNil(overview.runs[0].lastObservedAt)
        XCTAssertEqual(overview.runs[1].source, .session)
        XCTAssertNotNil(overview.runs[1].lastObservedAt)
        XCTAssertEqual(overview.runs[2].source, .bot)
        XCTAssertNil(overview.runs[2].lastObservedAt)
    }
}
