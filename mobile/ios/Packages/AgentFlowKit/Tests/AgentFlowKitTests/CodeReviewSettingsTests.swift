@testable import AgentFlowData
@testable import AgentFlowDesignSystem
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import SwiftUI
import XCTest
#if os(macOS)
import AppKit
#endif

private final class ReviewConfigMockURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        lock.unlock()
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        Self.lock.lock()
        let active = Self.handler
        Self.lock.unlock()
        guard let active else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        do {
            let (response, data) = try active(request)
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}

private final class ReviewMockTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var storage: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws {
        lock.lock()
        storage[key] = token
        lock.unlock()
    }

    func loadToken(forKey key: String) -> String? {
        lock.lock()
        defer { lock.unlock() }
        return storage[key]
    }

    func deleteToken(forKey key: String) {
        lock.lock()
        storage.removeValue(forKey: key)
        lock.unlock()
    }
}

private final class ReviewResultBox: @unchecked Sendable {
    private let lock = NSLock()
    private var result: Result<(HTTPURLResponse, Data), Error>?

    func set(_ value: Result<(HTTPURLResponse, Data), Error>) {
        lock.lock()
        result = value
        lock.unlock()
    }

    func get() throws -> (HTTPURLResponse, Data) {
        lock.lock()
        defer { lock.unlock() }
        return try result!.get()
    }
}

private actor ReviewServerStub {
    struct RecordedRequest: Sendable {
        let method: String
        let path: String
        let query: String?
        let bodyData: Data?
    }

    var parallelReviewState: String? = "available"
    var requests: [RecordedRequest] = []
    var currentFloor: String = "cross_provider"
    var currentRevision: String = "rev-1"
    var currentPolicyParallel: Bool = true
    var currentPolicyRounds: Int = 2
    var nextConfigError: (status: Int, code: String, message: String)?
    var nextConfigOk: Bool = true
    var includeDuplicateProject: Bool = false

    func setIncludeDuplicateProject(_ enabled: Bool) {
        includeDuplicateProject = enabled
    }

    func setParallelReviewState(_ state: String?) {
        parallelReviewState = state
    }

    func setNextConfigError(status: Int, code: String, message: String) {
        nextConfigError = (status, code, message)
    }

    func setNextConfigOk(_ ok: Bool) {
        nextConfigOk = ok
    }

    func recordedRequests() -> [RecordedRequest] {
        requests
    }

    func handle(method: String, path: String, query: String?, bodyData: Data?) throws -> (Int, Data) {
        requests.append(RecordedRequest(method: method, path: path, query: query, bodyData: bodyData))

        if method == "GET" && path == "/api/snapshot" {
            var items: [String: Any] = [:]
            if let parallelReviewState {
                items["af.parallel_review"] = ["state": parallelReviewState]
            }
            var snapshotProjects: [[String: Any]] = [
                ["id": "proj-1", "name": "Alpha", "archivedAt": NSNull()],
                ["id": "proj-2", "name": "Beta", "archivedAt": NSNull()],
                ["id": "proj-old", "name": "Archived", "archivedAt": "2026-12-01T00:00:00Z"]
            ]
            if includeDuplicateProject {
                snapshotProjects.append(["id": "proj-1", "name": "Alpha Duplicate", "archivedAt": NSNull()])
            }
            let payload: [String: Any] = [
                "capabilities": ["schema": 1, "items": items],
                "projects": snapshotProjects,
                "af": [
                    "projects": [
                        ["id": "proj-1", "hold": NSNull()],
                        ["id": "proj-2", "hold": ["mode": "pause"]]
                    ],
                    "runs": [
                        [
                            "project": "proj-1",
                            "review": [
                                "slots": [
                                    ["reviewer": "codex", "verdict": "failover_in_progress"]
                                ]
                            ]
                        ]
                    ]
                ]
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }

        if method == "GET" && path == "/api/provider-accounts" {
            let payload: [String: Any] = [
                "accounts": [
                    [
                        "id": "acc-c1",
                        "account": ["id": "acc-c1", "providerKind": "claude", "label": "Claude Main", "enabled": true],
                        "status": ["authState": "ready", "quotaSnapshot": ["windows": []]]
                    ],
                    [
                        "id": "acc-x1",
                        "account": ["id": "acc-x1", "providerKind": "codex", "label": "Codex Primary", "enabled": true],
                        "status": ["authState": "ready", "quotaSnapshot": ["windows": []]]
                    ],
                    [
                        "id": "acc-x2",
                        "account": ["id": "acc-x2", "providerKind": "codex", "label": "Codex Backup", "enabled": true],
                        "status": ["authState": "expiring", "quotaSnapshot": ["windows": []]]
                    ]
                ]
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }

        if method == "GET" && path == "/api/usage/limits" {
            let payload: [String: Any] = [
                "windows": [
                    [
                        "provider": "codex",
                        "accountId": "acc-x1",
                        "windowId": "5h_session",
                        "label": "5h",
                        "status": "limited",
                        "usedPercent": 100.0,
                        "resetsAt": "2026-12-16T15:00:00Z",
                        "stale": false
                    ]
                ]
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }

        if method == "GET" && path == "/api/af/review/status" {
            let projectId = query?.split(separator: "&")
                .first(where: { $0.hasPrefix("projectId=") })
                .map { String($0.dropFirst("projectId=".count)) } ?? "proj-1"
            return (200, try JSONSerialization.data(withJSONObject: makeStatusPayload(projectId: projectId)))
        }

        if method == "PUT" && path == "/api/af/review/config" {
            if let err = nextConfigError {
                nextConfigError = nil
                let payload = ["error": ["code": err.code, "message": err.message]]
                return (err.status, try JSONSerialization.data(withJSONObject: payload))
            }
            let obj = (try? JSONSerialization.jsonObject(with: bodyData ?? Data())) as? [String: Any] ?? [:]
            let projectId = (obj["projectId"] as? String) ?? "proj-1"
            if let policy = obj["policy"] as? [String: Any] {
                currentPolicyParallel = (policy["parallel"] as? Bool) ?? currentPolicyParallel
                currentPolicyRounds = (policy["max_rounds"] as? Int) ?? currentPolicyRounds
            }
            currentRevision = "rev-2"
            let ok = nextConfigOk
            nextConfigOk = true
            let payload: [String: Any] = [
                "ok": ok,
                "status": makeStatusPayload(projectId: projectId)
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }

        if method == "POST" && path == "/api/af/review/floor" {
            let obj = (try? JSONSerialization.jsonObject(with: bodyData ?? Data())) as? [String: Any] ?? [:]
            let projectId = (obj["projectId"] as? String) ?? "proj-1"
            let confirm = (obj["confirm"] as? Bool) == true
            guard confirm else {
                let err = ["error": ["code": "confirmation_required", "message": "confirm: true required"]]
                return (400, try JSONSerialization.data(withJSONObject: err))
            }
            currentFloor = (obj["floor"] as? String) ?? currentFloor
            let payload: [String: Any] = [
                "ok": true,
                "status": makeStatusPayload(projectId: projectId)
            ]
            return (200, try JSONSerialization.data(withJSONObject: payload))
        }

        return (404, Data("{}".utf8))
    }

    private func makeStatusPayload(projectId: String) -> [String: Any] {
        [
            "projectId": projectId,
            "supportsReviewConfig": true,
            "supportsPolicyConfig": true,
            "degradedReason": NSNull(),
            "kitCapabilities": ["afdesk/6", "afdesk/9"],
            "floor": currentFloor,
            "required": currentFloor == "single" ? 1 : 2,
            "usableCount": 2,
            "runnerMaxParallelCap": 2,
            "maxParallelCap": 2,
            "recommendedMaxParallel": 2,
            "effectiveMaxParallel": currentPolicyParallel ? 2 : 1,
            "independentProviderCount": 2,
            "minRoundsCap": 1,
            "maxRoundsCap": 3,
            "drift": "none",
            "revision": currentRevision,
            "hasExtendedPolicy": true,
            "stackConflict": false,
            "stackPolicies": [],
            "policy": [
                "revision": currentRevision,
                "parallel": currentPolicyParallel,
                "max_rounds": currentPolicyRounds,
                "slots": [
                    [
                        "id": "slot-1",
                        "primary": [
                            "provider": "claude",
                            "account_id": "acc-c1",
                            "model": "claude-opus-4-6",
                            "effort": "high"
                        ],
                        "backups": []
                    ],
                    [
                        "id": "slot-2",
                        "primary": [
                            "provider": "codex",
                            "account_id": "acc-x1",
                            "model": "gpt-5.3-codex",
                            "effort": "medium"
                        ],
                        "backups": [
                            [
                                "provider": "codex",
                                "account_id": "acc-x2",
                                "model": "gpt-5.3-codex",
                                "effort": "low"
                            ]
                        ]
                    ]
                ]
            ],
            "declared": [
                "slots": [["provider": "claude"], ["provider": "codex"]],
                "maxParallel": 2
            ],
            "units": [
                [
                    "provider": "claude",
                    "pinned": true,
                    "credential": "subscription",
                    "loggedIn": true,
                    "disabled": false,
                    "usable": true,
                    "supportsEffort": true,
                    "accountCount": 1,
                    "accountLabels": ["Claude Main"],
                    "accountIds": ["acc-c1"]
                ],
                [
                    "provider": "codex",
                    "pinned": true,
                    "credential": "subscription",
                    "loggedIn": true,
                    "disabled": false,
                    "usable": true,
                    "supportsEffort": true,
                    "accountCount": 2,
                    "accountLabels": ["Codex Primary", "Codex Backup"],
                    "accountIds": ["acc-x1", "acc-x2"]
                ]
            ],
            "availableModels": [
                "claude": [
                    ["id": "claude-opus-4-6", "label": "Opus 4.6", "efforts": ["low", "medium", "high"], "defaultEffort": "high"]
                ],
                "codex": [
                    ["id": "gpt-5.3-codex", "label": "Codex 5.3", "efforts": ["low", "medium", "high"], "defaultEffort": "medium"]
                ]
            ],
            "supportsEffort": ["claude": true, "codex": true],
            "checkedAt": "2026-12-16T10:00:00Z"
        ]
    }
}

private actor StubReviewConfigClient: ReviewConfigClientProtocol {
    var contextResult: Result<ReviewWorkspaceContext, Error>
    var statusResults: [String: Result<ReviewStatus, Error>]
    var updateResult: Result<ReviewMutationResponse, Error>?
    var floorResult: Result<ReviewMutationResponse, Error>?

    var fetchStatusCalls: [(projectId: String, refresh: Bool)] = []
    var updateCalls: [UpdateReviewPolicyRequest] = []
    var floorCalls: [UpdateReviewFloorRequest] = []
    private var suspendNextRefresh = false
    private var refreshStartedContinuation: CheckedContinuation<Void, Never>?
    private var refreshResumeContinuation: CheckedContinuation<Void, Never>?

    func armSuspendedRefresh() {
        suspendNextRefresh = true
    }

    func waitUntilRefreshStarted() async {
        if refreshResumeContinuation != nil { return }
        await withCheckedContinuation { continuation in
            refreshStartedContinuation = continuation
        }
    }

    func releaseSuspendedRefresh() {
        refreshResumeContinuation?.resume()
        refreshResumeContinuation = nil
    }

    init(
        contextResult: Result<ReviewWorkspaceContext, Error>,
        statusResults: [String: Result<ReviewStatus, Error>] = [:]
    ) {
        self.contextResult = contextResult
        self.statusResults = statusResults
    }

    func setContextResult(_ next: Result<ReviewWorkspaceContext, Error>) {
        contextResult = next
    }

    func setStatusResult(_ next: Result<ReviewStatus, Error>, for projectId: String) {
        statusResults[projectId] = next
    }

    func setUpdateResult(_ next: Result<ReviewMutationResponse, Error>) {
        updateResult = next
    }

    func setFloorResult(_ next: Result<ReviewMutationResponse, Error>) {
        floorResult = next
    }

    func loadWorkspaceContext() async throws -> ReviewWorkspaceContext {
        try contextResult.get()
    }

    func fetchReviewStatus(projectId: String, refresh: Bool) async throws -> ReviewStatus {
        fetchStatusCalls.append((projectId, refresh))
        if refresh && suspendNextRefresh {
            suspendNextRefresh = false
            await withCheckedContinuation { continuation in
                refreshResumeContinuation = continuation
                refreshStartedContinuation?.resume()
                refreshStartedContinuation = nil
            }
        }
        guard let res = statusResults[projectId] else {
            throw DomainError.networkFailure("missing stub status for \(projectId)")
        }
        return try res.get()
    }

    func updateReviewConfig(_ request: UpdateReviewPolicyRequest) async throws -> ReviewMutationResponse {
        updateCalls.append(request)
        guard let res = updateResult else {
            throw DomainError.networkFailure("missing stub update result")
        }
        return try res.get()
    }

    func setReviewFloor(_ request: UpdateReviewFloorRequest) async throws -> ReviewMutationResponse {
        floorCalls.append(request)
        guard let res = floorResult else {
            throw DomainError.networkFailure("missing stub floor result")
        }
        return try res.get()
    }
}

final class CodeReviewSettingsTests: XCTestCase {
    private func makeLiveClient(
        server: ReviewServerStub,
        scope: MobileScope = .standard
    ) async throws -> LiveReviewConfigClient {
        ReviewConfigMockURLProtocol.configure { request in
            let bodyData: Data? = {
                if let data = request.httpBody { return data }
                guard let stream = request.httpBodyStream else { return nil }
                stream.open()
                defer { stream.close() }
                var data = Data()
                let bufferSize = 1024
                let buffer = UnsafeMutablePointer<UInt8>.allocate(capacity: bufferSize)
                defer { buffer.deallocate() }
                while stream.hasBytesAvailable {
                    let read = stream.read(buffer, maxLength: bufferSize)
                    if read > 0 { data.append(buffer, count: read) } else { break }
                }
                return data
            }()
            let url = try XCTUnwrap(request.url)
            let method = request.httpMethod ?? "GET"
            let path = url.path
            let query = url.query
            let box = ReviewResultBox()
            let sem = DispatchSemaphore(value: 0)
            Task {
                do {
                    let (status, respData) = try await server.handle(method: method, path: path, query: query, bodyData: bodyData)
                    let response = HTTPURLResponse(
                        url: url,
                        statusCode: status,
                        httpVersion: nil,
                        headerFields: ["Content-Type": "application/json"]
                    )!
                    box.set(.success((response, respData)))
                } catch {
                    box.set(.failure(error))
                }
                sem.signal()
            }
            sem.wait()
            return try box.get()
        }
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [ReviewConfigMockURLProtocol.self]
        let apiClient = AgentFlowAPIClient(session: URLSession(configuration: config))
        let profileStore = RemoteProfileStore(tokenStore: ReviewMockTokenStore(), apiClient: apiClient)
        let profile = RemoteHostProfile(
            id: "desk-review",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net")),
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "tok_review_test")
        _ = try await profileStore.selectProfile(id: profile.id)
        return LiveReviewConfigClient(api: apiClient, profileStore: profileStore, boundHost: profile)
    }

    private func sampleStatus(
        projectId: String = "proj-1",
        supportsReviewConfig: Bool = true,
        supportsPolicyConfig: Bool = true,
        degradedReason: String? = nil,
        floor: ReviewFloor = .crossProvider,
        usableCount: Int = 2,
        revision: String? = "rev-1",
        policy: ReviewPolicy? = nil,
        policyParseError: String? = nil,
        stackConflict: Bool = false,
        stackPolicies: [StackReviewPolicySnapshot] = [],
        units: [ReviewUnit]? = nil
    ) -> ReviewStatus {
        let defaultUnits = units ?? [
            ReviewUnit(
                provider: "claude",
                pinned: true,
                credential: "subscription",
                loggedIn: true,
                disabled: false,
                usable: true,
                supportsEffort: true,
                accountCount: 1,
                accountLabels: ["Claude Main"],
                accountIds: ["acc-c1"]
            ),
            ReviewUnit(
                provider: "codex",
                pinned: true,
                credential: "subscription",
                loggedIn: true,
                disabled: false,
                usable: true,
                supportsEffort: true,
                accountCount: 2,
                accountLabels: ["Codex Primary", "Codex Backup"],
                accountIds: ["acc-x1", "acc-x2"]
            )
        ]
        let defaultPolicy = policy ?? ReviewPolicy(
            revision: revision,
            parallel: true,
            maxRounds: 2,
            slots: [
                ReviewPolicySlot(
                    id: "slot-1",
                    primary: ReviewPolicyCandidate(provider: "claude", accountId: "acc-c1", model: "claude-opus-4-6", effort: "high"),
                    backups: []
                ),
                ReviewPolicySlot(
                    id: "slot-2",
                    primary: ReviewPolicyCandidate(provider: "codex", accountId: "acc-x1", model: "gpt-5.3-codex", effort: "medium"),
                    backups: [
                        ReviewPolicyCandidate(provider: "codex", accountId: "acc-x2", model: "gpt-5.3-codex", effort: "low")
                    ]
                )
            ]
        )
        return ReviewStatus(
            projectId: projectId,
            supportsReviewConfig: supportsReviewConfig,
            supportsPolicyConfig: supportsPolicyConfig,
            degradedReason: degradedReason,
            kitCapabilities: supportsPolicyConfig ? ["afdesk/6", "afdesk/9"] : ["afdesk/6"],
            floor: floor.rawValue,
            required: floor.requiredApprovals,
            usableCount: usableCount,
            runnerMaxParallelCap: 2,
            maxParallelCap: 2,
            recommendedMaxParallel: usableCount >= 2 ? 2 : 1,
            effectiveMaxParallel: defaultPolicy.parallel ? min(defaultPolicy.slots.count, 2) : 1,
            independentProviderCount: 2,
            minRoundsCap: 1,
            maxRoundsCap: 3,
            revision: revision,
            policy: defaultPolicy,
            hasExtendedPolicy: true,
            policyParseError: policyParseError,
            stackPolicies: stackPolicies,
            stackConflict: stackConflict,
            declared: ReviewDeclaredConfig(slots: [ReviewDeclaredSlot(provider: "claude")], maxParallel: 1),
            units: defaultUnits,
            availableModels: [
                "claude": [
                    ReviewModelOption(id: "claude-opus-4-6", label: "Opus 4.6", efforts: ["low", "medium", "high"], defaultEffort: "high"),
                    ReviewModelOption(id: "claude-sonnet-4-6", label: "Sonnet 4.6", efforts: ["low", "medium"], defaultEffort: "medium")
                ],
                "codex": [
                    ReviewModelOption(id: "gpt-5.3-codex", label: "Codex 5.3", efforts: ["low", "medium", "high"], defaultEffort: "medium")
                ]
            ],
            supportsEffort: ["claude": true, "codex": true],
            checkedAt: "2026-12-16T10:00:00Z"
        )
    }

    func testReviewStatusDecodingAndCanonicalPolicyEncodingRoundTrip() throws {
        let json = #"""
        {
          "projectId": "proj-alpha",
          "supportsReviewConfig": true,
          "supportsPolicyConfig": true,
          "degradedReason": "partial_backend_limit",
          "kitCapabilities": ["afdesk/6", "afdesk/9"],
          "floor": "cross_provider",
          "required": 2,
          "usableCount": 2,
          "runnerMaxParallelCap": 3,
          "maxParallelCap": 3,
          "recommendedMaxParallel": 2,
          "effectiveMaxParallel": 2,
          "independentProviderCount": 2,
          "minRoundsCap": 1,
          "maxRoundsCap": 3,
          "revision": "rev-42",
          "policy": {
            "revision": "rev-42",
            "parallel": true,
            "maxRounds": 2,
            "slots": [
              {
                "id": "slot-1",
                "primary": { "provider": "claude", "accountId": "acc-c1", "model": "claude-opus-4-6", "effort": "high" },
                "backups": [
                  { "provider": "codex", "account_id": "acc-x1", "model": "gpt-5.3-codex", "effort": "medium" }
                ]
              }
            ]
          },
          "policyParseError": "stack 'web': missing policy",
          "stackConflict": true,
          "stackPolicies": [
            {
              "stack": "rust",
              "profile": "default",
              "policy": {
                "parallel": true,
                "max_rounds": 2,
                "slots": [{ "id": "slot-1", "primary": { "provider": "claude", "account_id": "acc-c1" }, "backups": [] }]
              }
            }
          ],
          "declared": { "slots": [{ "provider": "claude" }], "max_parallel": 1 },
          "units": [
            { "provider": "claude", "pinned": true, "usable": true, "accountCount": 1, "accountLabels": ["Main"], "accountIds": ["acc-c1"] },
            { "provider": "codex", "pinned": true, "usable": false, "reason": "no_launcher", "accountCount": 0, "accountLabels": [], "accountIds": [] }
          ],
          "availableModels": {
            "claude": [{ "id": "claude-opus-4-6", "label": "Opus 4.6", "efforts": ["low", "high"], "defaultEffort": "high" }]
          },
          "supportsEffort": { "claude": true },
          "checkedAt": "2026-12-16T10:30:00Z"
        }
        """#
        let decoded = try JSONDecoder().decode(ReviewStatus.self, from: Data(json.utf8))
        XCTAssertEqual(decoded.projectId, "proj-alpha")
        XCTAssertEqual(decoded.degradedReason, "partial_backend_limit")
        XCTAssertEqual(decoded.policyParseError, "stack 'web': missing policy")
        XCTAssertTrue(decoded.stackConflict)
        XCTAssertEqual(decoded.stackPolicies.count, 1)
        XCTAssertEqual(decoded.policy?.maxRounds, 2)
        XCTAssertEqual(decoded.policy?.slots.first?.primary.accountId, "acc-c1")
        XCTAssertEqual(decoded.policy?.slots.first?.backups.first?.accountId, "acc-x1")
        XCTAssertEqual(decoded.units[1].accountIds, [])

        let draft = ReviewPolicyLogic.draft(from: decoded, providers: knownProviders)
        let request = ReviewPolicyLogic.buildUpdatePayload(projectId: "proj-alpha", draft: draft)
        let encoded = try JSONEncoder().encode(request)
        let wire = try XCTUnwrap(try JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        XCTAssertEqual(wire["projectId"] as? String, "proj-alpha")
        XCTAssertEqual(wire["revision"] as? String, "rev-42")
        let policyWire = try XCTUnwrap(wire["policy"] as? [String: Any])
        XCTAssertEqual(policyWire["max_rounds"] as? Int, 2)
        XCTAssertEqual(policyWire["parallel"] as? Bool, true)
        let slotsWire = try XCTUnwrap(policyWire["slots"] as? [[String: Any]])
        let primaryWire = try XCTUnwrap(slotsWire.first?["primary"] as? [String: Any])
        XCTAssertEqual(primaryWire["account_id"] as? String, "acc-c1")
        XCTAssertNil(primaryWire["accountId"])

        let floorReq = UpdateReviewFloorRequest(projectId: "proj-alpha", floor: .single, confirm: true)
        let floorData = try JSONEncoder().encode(floorReq)
        let floorWire = try XCTUnwrap(try JSONSerialization.jsonObject(with: floorData) as? [String: Any])
        XCTAssertEqual(floorWire["projectId"] as? String, "proj-alpha")
        XCTAssertEqual(floorWire["floor"] as? String, "single")
        XCTAssertEqual(floorWire["confirm"] as? Bool, true)
    }

    func testLiveClientStatusUpdateFloorAndCapabilityGating() async throws {
        let server = ReviewServerStub()
        let client = try await makeLiveClient(server: server, scope: .standard)

        let context = try await client.loadWorkspaceContext()
        XCTAssertTrue(context.parallelReviewAvailable)
        XCTAssertEqual(context.projects.map(\.id), ["proj-1", "proj-2"])
        XCTAssertEqual(context.projects.map(\.name), ["Alpha", "Beta"])
        XCTAssertTrue(context.isProjectHeld("proj-2"))
        XCTAssertFalse(context.isProjectHeld("proj-1"))
        XCTAssertEqual(context.accounts.count, 3)
        XCTAssertEqual(context.rateWindows.count, 1)
        XCTAssertEqual(context.activeRunSlots(for: "proj-1").first?.verdict, "failover_in_progress")

        let status = try await client.fetchReviewStatus(projectId: "proj-1", refresh: true)
        XCTAssertEqual(status.revision, "rev-1")
        XCTAssertEqual(status.parsedFloor, .crossProvider)

        var draft = ReviewPolicyLogic.draft(from: status, accounts: context.accounts, providers: knownProviders)
        draft.maxRounds = 3
        draft.parallel = false
        let updated = try await client.updateReviewConfig(
            ReviewPolicyLogic.buildUpdatePayload(projectId: "proj-1", draft: draft)
        )
        XCTAssertTrue(updated.ok)
        XCTAssertEqual(updated.status.revision, "rev-2")
        XCTAssertEqual(updated.status.policy?.maxRounds, 3)
        XCTAssertEqual(updated.status.policy?.parallel, false)

        let floorChanged = try await client.setReviewFloor(
            UpdateReviewFloorRequest(projectId: "proj-1", floor: .single, confirm: true)
        )
        XCTAssertEqual(floorChanged.status.parsedFloor, .single)
        XCTAssertEqual(floorChanged.status.required, 1)

        let floorRestored = try await client.setReviewFloor(
            UpdateReviewFloorRequest(projectId: "proj-1", floor: .crossProvider, confirm: true)
        )
        XCTAssertEqual(floorRestored.status.parsedFloor, .crossProvider)
        XCTAssertEqual(floorRestored.status.required, 2)

        let reqs = await server.recordedRequests()
        XCTAssertTrue(reqs.contains(where: { $0.method == "GET" && $0.path == "/api/af/review/status" && ($0.query?.contains("refresh=1") == true) }))
        XCTAssertTrue(reqs.contains(where: { $0.method == "PUT" && $0.path == "/api/af/review/config" }))
        XCTAssertEqual(reqs.filter { $0.method == "POST" && $0.path == "/api/af/review/floor" }.count, 2)

        await server.setParallelReviewState("unavailable")
        let disabledContext = try await client.loadWorkspaceContext()
        XCTAssertFalse(disabledContext.parallelReviewAvailable)
        XCTAssertTrue(disabledContext.accounts.isEmpty)
        XCTAssertTrue(disabledContext.rateWindows.isEmpty)
    }

    func testLiveClientRefusesFalseSaveAndReadOnlyMutations() async throws {
        let server = ReviewServerStub()
        let writeClient = try await makeLiveClient(server: server, scope: .standard)
        let status = try await writeClient.fetchReviewStatus(projectId: "proj-1", refresh: false)
        let payload = ReviewPolicyLogic.buildUpdatePayload(projectId: "proj-1", draft: ReviewPolicyLogic.draft(from: status, providers: knownProviders))

        await server.setNextConfigOk(false)
        do {
            _ = try await writeClient.updateReviewConfig(payload)
            XCTFail("expected false-save rejection when ok is false")
        } catch let error as DomainError {
            if case .networkFailure = error {
            } else {
                XCTFail("unexpected error: \(error)")
            }
        }

        await server.setNextConfigError(
            status: 409,
            code: "kit_too_old",
            message: "Project kit lacks afdesk/9; upgrade kit before configuring review policy."
        )
        do {
            _ = try await writeClient.updateReviewConfig(payload)
            XCTFail("expected kit_too_old error")
        } catch let error as DomainError {
            let formatted = ReviewPolicyLogic.formatError(error)
            XCTAssertTrue(formatted.isKitTooOld)
            XCTAssertTrue(formatted.detail.contains("Project kit lacks afdesk/9"))
        }

        let roServer = ReviewServerStub()
        let roClient = try await makeLiveClient(server: roServer, scope: .readonly)
        _ = try await roClient.fetchReviewStatus(projectId: "proj-1", refresh: false)

        do {
            _ = try await roClient.updateReviewConfig(payload)
            XCTFail("readonly profile must block PUT /api/af/review/config")
        } catch let error as DomainError {
            XCTAssertEqual(error, .serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 변경할 수 없습니다."))
        }

        do {
            _ = try await roClient.setReviewFloor(UpdateReviewFloorRequest(projectId: "proj-1", floor: .single, confirm: true))
            XCTFail("readonly profile must block POST /api/af/review/floor")
        } catch let error as DomainError {
            XCTAssertEqual(error, .serverRefused(code: "mobile_readonly", message: "읽기 전용 연결에서는 변경할 수 없습니다."))
        }

        let roReqs = await roServer.recordedRequests()
        XCTAssertFalse(roReqs.contains(where: { $0.method == "PUT" || $0.method == "POST" }))
    }

    func testPolicyDraftMutationsAccountBlockersAndSubscriptionTiers() {
        XCTAssertEqual(ReviewPolicyLogic.subscriptionSummary(usableAccountCount: 0).tier, .zero)
        XCTAssertEqual(ReviewPolicyLogic.subscriptionSummary(usableAccountCount: 1).tier, .single)
        XCTAssertEqual(ReviewPolicyLogic.subscriptionSummary(usableAccountCount: 3).tier, .multi)

        let status = sampleStatus()
        var draft = ReviewPolicyLogic.draft(from: status, providers: knownProviders)
        XCTAssertEqual(draft.slots.count, 2)

        draft = ReviewPolicyLogic.addReviewerSlot(to: draft, status: status, accounts: [], providers: knownProviders)
        XCTAssertEqual(draft.slots.count, 3)
        XCTAssertEqual(draft.slots[2].id, "slot-3")

        draft = ReviewPolicyLogic.updateSlotPrimary(
            in: draft,
            at: 0,
            model: .some("claude-sonnet-4-6"),
            effort: .some("high"),
            status: status,
            accounts: [],
            providers: knownProviders
        )
        XCTAssertEqual(draft.slots[0].primary.model, "claude-sonnet-4-6")
        XCTAssertNil(draft.slots[0].primary.effort)

        draft = ReviewPolicyLogic.addSlotBackup(to: draft, slotIndex: 0, status: status, accounts: [], providers: knownProviders)
        draft = ReviewPolicyLogic.addSlotBackup(to: draft, slotIndex: 0, status: status, accounts: [], providers: knownProviders)
        XCTAssertEqual(draft.slots[0].backups.count, 2)
        let firstBackupBefore = draft.slots[0].backups[0]
        let secondBackupBefore = draft.slots[0].backups[1]

        draft = ReviewPolicyLogic.moveSlotBackup(in: draft, slotIndex: 0, backupIndex: 1, delta: -1)
        XCTAssertEqual(draft.slots[0].backups[0], secondBackupBefore)
        XCTAssertEqual(draft.slots[0].backups[1], firstBackupBefore)

        draft = ReviewPolicyLogic.removeSlotBackup(from: draft, slotIndex: 0, backupIndex: 0)
        XCTAssertEqual(draft.slots[0].backups.count, 1)

        draft = ReviewPolicyLogic.removeReviewerSlot(from: draft, at: 2)
        draft = ReviewPolicyLogic.removeReviewerSlot(from: draft, at: 1)
        XCTAssertEqual(draft.slots.count, 1)
        draft = ReviewPolicyLogic.removeReviewerSlot(from: draft, at: 0)
        XCTAssertEqual(draft.slots.count, 1)

        let blockedStatus = sampleStatus(
            policy: ReviewPolicy(
                revision: "rev-1",
                parallel: false,
                maxRounds: 1,
                slots: [
                    ReviewPolicySlot(
                        id: "slot-1",
                        primary: ReviewPolicyCandidate(provider: "claude", accountId: ""),
                        backups: []
                    )
                ]
            ),
            units: [
                ReviewUnit(provider: "claude", pinned: true, usable: true, accountCount: 0, accountLabels: [], accountIds: [])
            ]
        )
        let blockedDraft = ReviewPolicyLogic.draft(from: blockedStatus, providers: knownProviders)
        let blockers = ReviewPolicyLogic.accountBlockers(draft: blockedDraft, status: blockedStatus, providers: knownProviders)
        XCTAssertEqual(blockers, ["slot-1 (claude)"])
        XCTAssertFalse(
            ReviewPolicyLogic.canSaveDraft(
                status: blockedStatus,
                draft: blockedDraft,
                baseline: blockedDraft,
                canEditWorkspace: true,
                isSaving: false,
                providers: knownProviders
            )
        )
    }

    func testLifecycleBadgesDistinguishAllEightStatesAndVerbatimUnusableReason() {
        let unit = ReviewUnit(provider: "codex", pinned: true, loggedIn: true, usable: true, accountCount: 2, accountIds: ["acc-x1", "acc-x2"])
        let accounts = [
            ReviewAccountRecord(id: "acc-x1", providerKind: "codex", label: "Primary", enabled: true, authState: "expiring"),
            ReviewAccountRecord(id: "acc-x2", providerKind: "codex", label: "Old", enabled: false, archivedAt: "2026-12-01")
        ]
        let windows = [
            ReviewRateLimitWindow(provider: "codex", windowId: "5h_window", status: "limited", usedPercent: 100, resetsAt: "2026-12-16T15:00:00Z"),
            ReviewRateLimitWindow(provider: "codex", windowId: "weekly_7d", status: "warning", usedPercent: 88, resetsAt: "2026-12-20T00:00:00Z")
        ]
        let runSlots = [
            ReviewRunSlotSignal(reviewer: "codex", verdict: "failover_retry"),
            ReviewRunSlotSignal(reviewer: "codex", verdict: "hold_waiting")
        ]
        let badges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
            unit: unit,
            accounts: accounts,
            windows: windows,
            projectHeld: false,
            activeRunSlots: runSlots,
            providers: knownProviders
        )
        let kinds = Set(badges.map(\.kind))
        XCTAssertTrue(kinds.contains(.quota5h))
        XCTAssertTrue(kinds.contains(.quotaWeekly))
        XCTAssertTrue(kinds.contains(.cancelled))
        XCTAssertTrue(kinds.contains(.reauth))
        XCTAssertTrue(kinds.contains(.failingOver))
        XCTAssertTrue(kinds.contains(.held))

        let loggedOutUnit = ReviewUnit(provider: "claude", loggedIn: false, usable: false, reason: "logged_out")
        let authLostBadges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
            unit: loggedOutUnit,
            accounts: [],
            windows: [],
            projectHeld: false,
            activeRunSlots: [],
            providers: knownProviders
        )
        XCTAssertEqual(authLostBadges.map(\.kind), [.authLost])

        let readyUnit = ReviewUnit(provider: "claude", loggedIn: true, usable: true)
        let resumeBadges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
            unit: readyUnit,
            accounts: [],
            windows: [],
            projectHeld: false,
            activeRunSlots: [],
            providers: knownProviders
        )
        XCTAssertEqual(resumeBadges.map(\.kind), [.resume])

        let customUnusable = ReviewUnit(provider: "claude", loggedIn: true, usable: false, reason: "custom_sandbox_lock_42")
        let unusableBadges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
            unit: customUnusable,
            accounts: [],
            windows: [],
            projectHeld: false,
            activeRunSlots: [],
            providers: knownProviders
        )
        XCTAssertEqual(unusableBadges.map(\.kind), [.unavailable])
        XCTAssertTrue(unusableBadges.first?.detail?.contains("custom_sandbox_lock_42") == true)

        let combinedUnusable = ReviewUnit(provider: "codex", loggedIn: true, usable: false, reason: "no_launcher")
        let combinedBadges = ReviewPolicyLogic.classifyUnitLifecycleBadges(
            unit: combinedUnusable,
            accounts: [],
            windows: [ReviewRateLimitWindow(provider: "codex", windowId: "5h_window", status: "limited", usedPercent: 100)],
            projectHeld: true,
            activeRunSlots: [],
            providers: knownProviders
        )
        XCTAssertTrue(combinedBadges.contains(where: { $0.kind == .quota5h }))
        XCTAssertTrue(combinedBadges.contains(where: { $0.kind == .held }))
        XCTAssertTrue(combinedBadges.contains(where: { $0.kind == .unavailable && ($0.detail?.contains("no_launcher") == true) }))
    }

    @MainActor
    func testViewModelDegradedLockedConflictAndReadOnlyEnforcement() async {
        let degradedStatus = sampleStatus(
            supportsReviewConfig: false,
            supportsPolicyConfig: false,
            degradedReason: "af_unavailable_exact_reason",
            usableCount: 0,
            policyParseError: "malformed_slots_line_9",
            stackConflict: true
        )
        let context = ReviewWorkspaceContext(
            parallelReviewAvailable: true,
            projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")]
        )
        let stub = StubReviewConfigClient(
            contextResult: .success(context),
            statusResults: ["proj-1": .success(degradedStatus)]
        )
        let vm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await vm.loadInitial(client: stub)

        XCTAssertFalse(vm.canEditPolicy)
        XCTAssertFalse(vm.canEditFloor)
        XCTAssertFalse(vm.canSave)
        XCTAssertTrue(vm.lockReasons.contains(where: { $0.contains("af_unavailable_exact_reason") }))
        XCTAssertTrue(vm.lockReasons.contains(where: { $0.contains("malformed_slots_line_9") }))

        let normalStatus = sampleStatus()
        await stub.setStatusResult(.success(normalStatus), for: "proj-1")
        await vm.refresh(client: stub, clearDraft: true)
        XCTAssertTrue(vm.canEditPolicy)
        XCTAssertTrue(vm.canEditFloor)

        vm.setMaxRounds(3)
        XCTAssertTrue(vm.isDirty)
        XCTAssertEqual(vm.activeDraft?.maxRounds, 3)

        await stub.setUpdateResult(
            .failure(DomainError.serverRefused(code: "review_revision_conflict", message: "stale rev-1 vs rev-9"))
        )
        await vm.savePolicy(client: stub)
        XCTAssertEqual(vm.policyError?.isConflict, true)
        XCTAssertTrue(vm.policyError?.detail.contains("stale rev-1 vs rev-9") == true)
        XCTAssertEqual(vm.activeDraft?.maxRounds, 3)

        let roVm = CodeReviewSettingsViewModel(canEditWorkspace: false)
        await roVm.loadInitial(client: stub)
        XCTAssertFalse(roVm.canEditPolicy)
        XCTAssertFalse(roVm.canEditFloor)
        XCTAssertFalse(roVm.canSave)

        let updateCountBefore = await stub.updateCalls.count
        let floorCountBefore = await stub.floorCalls.count
        await roVm.savePolicy(client: stub)
        XCTAssertEqual(roVm.policyError?.isReadOnly, true)
        roVm.requestFloorChange(.single)
        XCTAssertNil(roVm.pendingFloorConfirmation)
        XCTAssertEqual(roVm.policyError?.isReadOnly, true)
        await roVm.confirmFloorChange(.single, client: stub)
        XCTAssertNil(roVm.pendingFloorConfirmation)
        let updateCountAfter = await stub.updateCalls.count
        let floorCountAfter = await stub.floorCalls.count
        XCTAssertEqual(updateCountAfter, updateCountBefore)
        XCTAssertEqual(floorCountAfter, floorCountBefore)
    }

    @MainActor
    func testViewModelCancelledLoadStopsTheSpinnerWithoutAnError() async {
        let stub = StubReviewConfigClient(contextResult: .failure(CancellationError()))
        let vm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await vm.loadInitial(client: stub)
        XCTAssertFalse(vm.isLoadingContext)
        XCTAssertNil(vm.loadError)

        await stub.setContextResult(.success(ReviewWorkspaceContext(
            parallelReviewAvailable: true, projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")]
        )))
        await stub.setStatusResult(.failure(CancellationError()), for: "proj-1")
        await vm.loadInitial(client: stub)
        XCTAssertFalse(vm.isLoadingStatus)
        XCTAssertNil(vm.loadError)
    }

    @MainActor
    func testViewModelDisabledCapabilityFiresZeroReviewCallsAndFloorConfirmationWorks() async throws {
        let disabledStub = StubReviewConfigClient(
            contextResult: .success(ReviewWorkspaceContext(parallelReviewAvailable: false, projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")]))
        )
        let disabledVm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await disabledVm.loadInitial(client: disabledStub)
        let disabledCalls = await disabledStub.fetchStatusCalls.count
        XCTAssertEqual(disabledCalls, 0)
        XCTAssertNil(disabledVm.status)

        let initialStatus = sampleStatus(floor: .crossProvider)
        let singleFloorStatus = sampleStatus(floor: .single)
        let stub = StubReviewConfigClient(
            contextResult: .failure(DomainError.networkFailure("temporary outage")),
            statusResults: ["proj-1": .success(initialStatus)]
        )
        let vm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await vm.loadInitial(client: stub)
        XCTAssertEqual(vm.loadError, "네트워크 오류로 요청을 처리하지 못했습니다.")

        await stub.setContextResult(.success(ReviewWorkspaceContext(parallelReviewAvailable: true, projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")])))
        await stub.setFloorResult(.success(ReviewMutationResponse(ok: true, status: singleFloorStatus)))
        await vm.loadInitial(client: stub)
        XCTAssertNil(vm.loadError)
        XCTAssertEqual(vm.status?.parsedFloor, .crossProvider)

        vm.requestFloorChange(.single)
        XCTAssertEqual(vm.pendingFloorConfirmation, .single)
        let capturedFloor = try XCTUnwrap(vm.pendingFloorConfirmation)
        vm.pendingFloorConfirmation = nil
        await vm.confirmFloorChange(capturedFloor, client: stub)
        XCTAssertNil(vm.pendingFloorConfirmation)
        XCTAssertEqual(vm.status?.parsedFloor, .single)
        let floorCalls = await stub.floorCalls
        XCTAssertEqual(floorCalls, [UpdateReviewFloorRequest(projectId: "proj-1", floor: .single, confirm: true)])
    }

    @MainActor
    func testSaveInvalidatesInFlightRefreshAndConnectionSwitchClearsStaleHostState() async throws {
        let rev1 = sampleStatus(revision: "rev-1")
        let rev2 = sampleStatus(
            revision: "rev-2",
            policy: ReviewPolicy(
                revision: "rev-2",
                parallel: true,
                maxRounds: 3,
                slots: rev1.policy?.slots ?? []
            )
        )
        let context = ReviewWorkspaceContext(
            parallelReviewAvailable: true,
            projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")]
        )
        let stub = StubReviewConfigClient(
            contextResult: .success(context),
            statusResults: ["proj-1": .success(rev1)]
        )
        await stub.setUpdateResult(.success(ReviewMutationResponse(ok: true, status: rev2)))

        let vm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await vm.loadInitial(client: stub)
        vm.setMaxRounds(3)
        XCTAssertTrue(vm.canSave)

        await stub.armSuspendedRefresh()
        let refreshTask = Task {
            await vm.refresh(client: stub, clearDraft: false)
        }
        await stub.waitUntilRefreshStarted()
        XCTAssertTrue(vm.isLoadingStatus)
        XCTAssertFalse(vm.canSave)

        await vm.savePolicy(client: stub)
        XCTAssertEqual(vm.status?.revision, "rev-2")
        XCTAssertEqual(vm.status?.policy?.maxRounds, 3)

        await stub.releaseSuspendedRefresh()
        await refreshTask.value
        XCTAssertEqual(vm.status?.revision, "rev-2")
        XCTAssertFalse(vm.isLoadingStatus)

        vm.setMaxRounds(1)
        XCTAssertTrue(vm.isDirty)
        let hostBStub = StubReviewConfigClient(
            contextResult: .failure(DomainError.networkFailure("host B unreachable"))
        )
        vm.resetForConnectionChange(canEditWorkspace: true)
        XCTAssertNil(vm.status)
        XCTAssertNil(vm.activeDraft)
        XCTAssertFalse(vm.canSave)
        await vm.loadInitial(client: hostBStub)
        XCTAssertNil(vm.status)
        XCTAssertNil(vm.activeDraft)
        XCTAssertEqual(vm.loadError, "네트워크 오류로 요청을 처리하지 못했습니다.")
        await vm.savePolicy(client: hostBStub)
        let hostBMutations = await hostBStub.updateCalls.count
        XCTAssertEqual(hostBMutations, 0)
    }

    func testDuplicateProjectIdsInSnapshotDoNotCrashContextLoading() async throws {
        let server = ReviewServerStub()
        await server.setIncludeDuplicateProject(true)
        let client = try await makeLiveClient(server: server, scope: .standard)
        let context = try await client.loadWorkspaceContext()
        XCTAssertEqual(context.projects.map(\.id), ["proj-1", "proj-2"])
        XCTAssertEqual(context.projects.first?.name, "Alpha")
    }

    func testSettingsHubCapabilityGatingAndModelSettingsParallelReviewFlag() throws {
        XCTAssertEqual(DeskPreference.matches("코드 리뷰"), [])
        XCTAssertEqual(DeskPreference.matches("코드 리뷰", parallelReviewAvailable: false), [])
        XCTAssertEqual(DeskPreference.matches("코드 리뷰", parallelReviewAvailable: true), [.codeReview])
        XCTAssertEqual(DeskPreference.matches("병렬 리뷰", parallelReviewAvailable: true), [.codeReview])

        let cases: [(String, Bool)] = [
            ("", false),
            (#""capabilities":{"schema":1,"items":{}},"#, false),
            (#""capabilities":{"schema":2,"items":{"af.parallel_review":{"state":"available"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"af.parallel_review":{"state":"unavailable","reason":"disabled"}}},"#, false),
            (#""capabilities":{"schema":1,"items":{"af.parallel_review":{"state":"available"}}},"#, true)
        ]
        for (capabilities, expected) in cases {
            let body = #"{\#(capabilities)"settings":{"imageGeneration":{"engine":"auto"}}}"#
            let decoded = try JSONDecoder().decode(WorkspaceClient.ModelSettings.self, from: Data(body.utf8))
            XCTAssertEqual(decoded.parallelReviewAvailable, expected)
        }
    }

    @MainActor
    func testCodeReviewSettingsViewRendersInDarkLightAndAccessibilityDynamicType() async {
        let context = ReviewWorkspaceContext(
            parallelReviewAvailable: true,
            projects: [ReviewProjectOption(id: "proj-1", name: "Alpha")]
        )
        let stub = StubReviewConfigClient(
            contextResult: .success(context),
            statusResults: ["proj-1": .success(sampleStatus())]
        )
        let vm = CodeReviewSettingsViewModel(canEditWorkspace: true)
        await vm.loadInitial(client: stub)

        #if os(macOS)
        for scheme in [ColorScheme.light, ColorScheme.dark] {
            for dynamicType in [DynamicTypeSize.medium, DynamicTypeSize.accessibility3] {
                let view = CodeReviewSettingsView(viewModel: vm, client: stub)
                    .environment(\.colorScheme, scheme)
                    .environment(\.dynamicTypeSize, dynamicType)
                    .frame(width: 390)
                let controller = NSHostingController(rootView: view)
                let size = controller.sizeThatFits(in: CGSize(width: 390, height: 2400))
                XCTAssertGreaterThan(size.height, 300)
                XCTAssertLessThanOrEqual(size.width, 390.5)
            }
        }
        #endif
    }
}
