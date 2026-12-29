@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

private final class CapabilitiesURLProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: ((URLRequest) throws -> (HTTPURLResponse, Data))?
    nonisolated(unsafe) private static var capturedRequests: [URLRequest] = []

    static func configure(_ block: @escaping (URLRequest) throws -> (HTTPURLResponse, Data)) {
        lock.lock()
        handler = block
        capturedRequests = []
        lock.unlock()
    }

    static func recordedRequests() -> [URLRequest] {
        lock.lock()
        defer { lock.unlock() }
        return capturedRequests
    }

    override class func canInit(with request: URLRequest) -> Bool {
        true
    }

    override class func canonicalRequest(for request: URLRequest) -> URLRequest {
        request
    }

    override func startLoading() {
        Self.lock.lock()
        Self.capturedRequests.append(request)
        let activeHandler = Self.handler
        Self.lock.unlock()

        guard let activeHandler else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }

        do {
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

final class ConnectionsCapabilitiesTests: XCTestCase {
    private static let serverFixtureJSON = """
    {
      "channels": [
        {
          "id": "gmail",
          "canReceive": true,
          "canDraft": true,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "imap",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": false,
          "supportsSmtp": false,
          "readOnlyMode": true,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "telegram",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": true
        },
        {
          "id": "slack",
          "canReceive": true,
          "canDraft": true,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "discord",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "whatsapp",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "x",
          "canReceive": false,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "linkedin",
          "canReceive": false,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "threads",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "webhook",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": false,
          "supportsSmtp": false,
          "readOnlyMode": true,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "personal_mail",
          "canReceive": true,
          "canDraft": true,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        },
        {
          "id": "personal_calendar",
          "canReceive": true,
          "canDraft": false,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        }
      ],
      "mcp": {
        "scopeModes": ["all_allowed_bots", "selected_bots_only"],
        "desktopOnlyInstall": true
      },
      "externalBots": {
        "pairingSupported": false,
        "optInDefaultOff": true,
        "fixedSecurityLocks": ["read_only", "no_tools", "no_host_access"],
        "oneClickRevoke": true,
        "catalog": [
          { "id": "muse_ai", "status": "planned" },
          { "id": "pickle", "status": "planned" }
        ]
      }
    }
    """

    private func makeClient(scope: MobileScope = .readonly) async throws -> WorkspaceClient {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [CapabilitiesURLProtocol.self]
        let session = URLSession(configuration: config)
        let apiClient = AgentFlowAPIClient(session: session)
        let tokenStore = InMemoryTokenStore()
        let profileStore = RemoteProfileStore(tokenStore: tokenStore, apiClient: apiClient)
        let baseURL = try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: baseURL,
            scope: scope
        )
        try await profileStore.saveProfile(profile, bearerToken: "cds_test_token")
        _ = try await profileStore.selectProfile(id: profile.id)
        return WorkspaceClient(api: apiClient, profiles: profileStore, host: profile)
    }

    private func httpResponse(status: Int = 200) throws -> HTTPURLResponse {
        let url = try XCTUnwrap(URL(string: "https://desk.tail.ts.net/api/connections/capabilities"))
        return try XCTUnwrap(
            HTTPURLResponse(
                url: url,
                statusCode: status,
                httpVersion: "HTTP/1.1",
                headerFields: ["Content-Type": "application/json"]
            )
        )
    }

    func testClientFetchesExactServerCapabilitiesForReadOnlyMobileTokenWithoutExternalBotsEndpoint() async throws {
        let client = try await makeClient(scope: .readonly)
        let payload = Data(Self.serverFixtureJSON.utf8)
        let response = try httpResponse(status: 200)
        CapabilitiesURLProtocol.configure { _ in
            (response, payload)
        }

        let decoded = try await client.connectionsCapabilities()
        let requests = CapabilitiesURLProtocol.recordedRequests()
        XCTAssertEqual(requests.count, 1)
        XCTAssertEqual(requests.first?.httpMethod, "GET")
        XCTAssertEqual(requests.first?.url?.path, "/api/connections/capabilities")
        XCTAssertEqual(requests.first?.value(forHTTPHeaderField: "Authorization"), "Bearer cds_test_token")
        XCTAssertFalse(requests.contains { ($0.url?.path ?? "").contains("external-bots") })

        XCTAssertEqual(decoded.channels.count, 12)
        XCTAssertEqual(decoded.mcp.scopeModes, ["all_allowed_bots", "selected_bots_only"])
        XCTAssertTrue(decoded.mcp.desktopOnlyInstall)
        XCTAssertFalse(decoded.externalBots.pairingSupported)
        XCTAssertTrue(decoded.externalBots.optInDefaultOff)
        XCTAssertEqual(decoded.externalBots.fixedSecurityLocks, ["read_only", "no_tools", "no_host_access"])
        XCTAssertTrue(decoded.externalBots.oneClickRevoke)
        XCTAssertEqual(
            decoded.externalBots.catalog,
            [
                ExternalBotCatalogEntry(id: "muse_ai", status: "planned"),
                ExternalBotCatalogEntry(id: "pickle", status: "planned")
            ]
        )

        let gmail = ChannelCapability.resolve(kind: "gmail", serverCapabilities: decoded)
        XCTAssertTrue(gmail.canRead)
        XCTAssertTrue(gmail.canSearch)
        XCTAssertTrue(gmail.canDraft)
        XCTAssertTrue(gmail.canSend)
        XCTAssertTrue(gmail.requiresApprovalForSend)
        XCTAssertFalse(gmail.readOnlyMode)
        XCTAssertEqual(gmail.summaryKo, "읽기 · 검색 · 승인 후 답장 발송")

        let imap = ChannelCapability.resolve(kind: "imap_smtp", serverCapabilities: decoded)
        XCTAssertTrue(imap.canRead)
        XCTAssertFalse(imap.canDraft)
        XCTAssertFalse(imap.canSend)
        XCTAssertFalse(imap.supportsSmtp)
        XCTAssertTrue(imap.readOnlyMode)
        XCTAssertEqual(imap.summaryKo, "읽기 전용 · SMTP 발송 미지원")

        let threads = ChannelCapability.resolve(kind: "threads", serverCapabilities: decoded)
        XCTAssertTrue(threads.canRead)
        XCTAssertFalse(threads.canDraft)
        XCTAssertTrue(threads.canSend)
        XCTAssertTrue(threads.requiresApprovalForSend)
        XCTAssertFalse(threads.isDraftOnly)
        XCTAssertEqual(threads.summaryKo, "수신 · 승인 후 발송")

        let linkedin = ChannelCapability.resolve(kind: "linkedin", serverCapabilities: decoded)
        XCTAssertFalse(linkedin.canRead)
        XCTAssertTrue(linkedin.canSend)
        XCTAssertTrue(linkedin.requiresApprovalForSend)
        XCTAssertEqual(linkedin.summaryKo, "수신 미지원 · 승인 후 발송")

        let x = ChannelCapability.resolve(kind: "x", serverCapabilities: decoded)
        XCTAssertFalse(x.canRead)
        XCTAssertTrue(x.canSend)
        XCTAssertTrue(x.requiresApprovalForSend)
        XCTAssertEqual(x.summaryKo, "수신 미지원 · 승인 후 발송")

        let whatsapp = ChannelCapability.resolve(kind: "whatsapp", serverCapabilities: decoded)
        XCTAssertTrue(whatsapp.canRead)
        XCTAssertTrue(whatsapp.canSend)
        XCTAssertTrue(whatsapp.requiresApprovalForSend)
        XCTAssertEqual(whatsapp.summaryKo, "수신 · 승인 후 발송")

        let slack = ChannelCapability.resolve(kind: "slack", serverCapabilities: decoded)
        XCTAssertTrue(slack.canRead)
        XCTAssertTrue(slack.canDraft)
        XCTAssertTrue(slack.canSend)
        XCTAssertTrue(slack.requiresApprovalForSend)
        XCTAssertFalse(slack.isDraftOnly)
        XCTAssertEqual(slack.summaryKo, "수신 · 초안 · 승인 후 발송")

        let telegram = ChannelCapability.resolve(kind: "telegram", serverCapabilities: decoded)
        XCTAssertTrue(telegram.canRead)
        XCTAssertTrue(telegram.supportsAutoIngest)
        XCTAssertEqual(telegram.summaryKo, "자동 수신 · 승인 후 발송")

        let webhook = ChannelCapability.resolve(kind: "webhook", serverCapabilities: decoded)
        XCTAssertTrue(webhook.readOnlyMode)
        XCTAssertFalse(webhook.canSend)
        XCTAssertEqual(webhook.summaryKo, "수신 전용")
    }

    func testServerVariantFlagsOverrideStaticFallbackForGmailThreadsAndImap() throws {
        let variantJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": false,
              "canSendAfterApproval": false,
              "supportsSmtp": false,
              "readOnlyMode": true,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            },
            {
              "id": "threads",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": false,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            },
            {
              "id": "imap",
              "canReceive": true,
              "canDraft": false,
              "canSendAfterApproval": true,
              "supportsSmtp": true,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": {
            "scopeModes": ["selected_bots_only"],
            "desktopOnlyInstall": true
          },
          "externalBots": {
            "pairingSupported": true,
            "optInDefaultOff": false,
            "fixedSecurityLocks": ["read_only", "no_tools"],
            "oneClickRevoke": false,
            "catalog": [
              { "id": "muse_ai", "status": "beta" }
            ]
          }
        }
        """

        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(variantJSON.utf8))
        let gmailReadOnly = ChannelCapability.resolve(kind: "gmail", serverCapabilities: caps)
        XCTAssertTrue(gmailReadOnly.readOnlyMode)
        XCTAssertFalse(gmailReadOnly.canSend)
        XCTAssertFalse(gmailReadOnly.requiresApprovalForSend)
        XCTAssertEqual(gmailReadOnly.summaryKo, "읽기 전용")

        let gmailRow = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "ch-g",
                kind: "gmail",
                label: "업무 Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(gmailRow.requiresSendApprovalNote)

        let threadsDraft = ChannelCapability.resolve(kind: "threads", serverCapabilities: caps)
        XCTAssertTrue(threadsDraft.isDraftOnly)
        XCTAssertFalse(threadsDraft.canSend)
        XCTAssertEqual(threadsDraft.summaryKo, "초안 전용")

        let imapSmtp = ChannelCapability.resolve(kind: "imap_smtp", serverCapabilities: caps)
        XCTAssertTrue(imapSmtp.supportsSmtp)
        XCTAssertTrue(imapSmtp.canSend)
        XCTAssertFalse(imapSmtp.readOnlyMode)
        XCTAssertEqual(imapSmtp.summaryKo, "수신 · 승인 후 발송 · SMTP 지원")

        let summary = ConnectionsCapabilitiesSummaryModel(capabilities: caps)
        XCTAssertEqual(summary.mcpScopeSummaryKo, "선택한 봇만")
        XCTAssertEqual(summary.externalBotPairingLabelKo, "연결 지원 켜짐")
        XCTAssertEqual(summary.externalBotDefaultLabelKo, "기본값 켜짐")
        XCTAssertEqual(summary.externalBotRevokeLabelKo, "데스크톱에서 연결 해제")
        XCTAssertEqual(summary.externalBotSecurityLocksLabelKo, "읽기 전용 · 도구 실행 꺼짐")
        XCTAssertEqual(summary.externalBotCatalogRows.first?.displayName, "Muse AI")
        XCTAssertEqual(summary.externalBotCatalogRows.first?.statusLabelKo, "시험 운영")
    }

    func testDecodeFailsClosedOnMissingFieldsDuplicatesAndEmptyValues() {
        let missingFieldJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true
            }
          ],
          "mcp": { "scopeModes": [], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": [],
            "oneClickRevoke": true,
            "catalog": []
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(missingFieldJSON.utf8))
        )

        let duplicateNormalizedJSON = """
        {
          "channels": [
            {
              "id": "imap",
              "canReceive": true,
              "canDraft": false,
              "canSendAfterApproval": false,
              "supportsSmtp": false,
              "readOnlyMode": true,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            },
            {
              "id": "imap_smtp",
              "canReceive": true,
              "canDraft": false,
              "canSendAfterApproval": false,
              "supportsSmtp": false,
              "readOnlyMode": true,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(duplicateNormalizedJSON.utf8))
        )

        let emptyChannelIdJSON = """
        {
          "channels": [
            {
              "id": "   ",
              "canReceive": true,
              "canDraft": false,
              "canSendAfterApproval": false,
              "supportsSmtp": false,
              "readOnlyMode": true,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyChannelIdJSON.utf8))
        )

        let emptyChannelsJSON = """
        {
          "channels": [],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyChannelsJSON.utf8))
        )

        let emptyScopeModesJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": [], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyScopeModesJSON.utf8))
        )

        let duplicateScopeModesJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots", " ALL_ALLOWED_BOTS "], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(duplicateScopeModesJSON.utf8))
        )

        let emptyLocksArrayJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": [],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyLocksArrayJSON.utf8))
        )

        let duplicateLocksJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only", " READ_ONLY "],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(duplicateLocksJSON.utf8))
        )

        let emptyCatalogJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": []
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyCatalogJSON.utf8))
        )

        let duplicateCatalogJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": ["read_only"],
            "oneClickRevoke": true,
            "catalog": [
              { "id": "muse_ai", "status": "planned" },
              { "id": "MUSE_AI", "status": "beta" }
            ]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(duplicateCatalogJSON.utf8))
        )

        let emptyLockJSON = """
        {
          "channels": [
            {
              "id": "gmail",
              "canReceive": true,
              "canDraft": true,
              "canSendAfterApproval": true,
              "supportsSmtp": false,
              "readOnlyMode": false,
              "requiresDesktopSetup": true,
              "supportsAutoIngest": false
            }
          ],
          "mcp": { "scopeModes": ["all_allowed_bots"], "desktopOnlyInstall": true },
          "externalBots": {
            "pairingSupported": false,
            "optInDefaultOff": true,
            "fixedSecurityLocks": [""],
            "oneClickRevoke": true,
            "catalog": [{ "id": "muse_ai", "status": "planned" }]
          }
        }
        """
        XCTAssertThrowsError(
            try DtoMapper.decodeConnectionsCapabilities(from: Data(emptyLockJSON.utf8))
        )
    }

    func testClientFailsClosedOnHttpErrors() async throws {
        let client = try await makeClient(scope: .standard)
        let cases: [(Int, String)] = [
            (401, "{\"error\":{\"code\":\"unauthorized\",\"message\":\"expired\"}}"),
            (403, "{\"error\":{\"code\":\"denied\",\"message\":\"blocked\"}}"),
            (500, "{\"error\":{\"code\":\"internal\",\"message\":\"boom\"}}")
        ]
        for (status, json) in cases {
            let response = try httpResponse(status: status)
            let body = Data(json.utf8)
            CapabilitiesURLProtocol.configure { _ in
                (response, body)
            }
            do {
                _ = try await client.connectionsCapabilities()
                XCTFail("Expected failure for HTTP \(status)")
            } catch {
                if status == 401 {
                    XCTAssertEqual(error as? DomainError, .unauthorized)
                } else if status == 403 {
                    XCTAssertEqual(error as? DomainError, .serverRefused(code: "denied", message: "blocked"))
                }
            }
        }
    }

    func testReadOnlyBannerAndCapabilitiesSummaryCopyUseNaturalKoreanWithoutJargon() throws {
        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(Self.serverFixtureJSON.utf8))
        let summary = ConnectionsCapabilitiesSummaryModel(capabilities: caps)

        XCTAssertEqual(
            UnifiedConnectionsCopy.externalBotReadOnlyNotice,
            "외부 봇 연결·해제는 데스크톱(웹·Mac)에서 할 수 있어요."
        )
        XCTAssertEqual(summary.mcpScopeSummaryKo, "모든 허용된 봇 · 선택한 봇만")
        XCTAssertTrue(summary.mcpDesktopOnlyInstall)
        XCTAssertEqual(summary.externalBotPairingLabelKo, "연결 지원 꺼짐")
        XCTAssertEqual(summary.externalBotDefaultLabelKo, "기본값 꺼짐")
        XCTAssertEqual(summary.externalBotRevokeLabelKo, "한 번에 연결 해제 지원")
        XCTAssertEqual(summary.externalBotSecurityLocksLabelKo, "읽기 전용 · 도구 실행 꺼짐 · 기기 접근 차단")
        XCTAssertEqual(
            summary.externalBotCatalogRows.map { "\($0.displayName):\($0.statusLabelKo)" },
            ["Muse AI:준비 중", "Pickle:준비 중"]
        )

        let strings = [
            UnifiedConnectionsCopy.externalBotReadOnlyNotice,
            UnifiedConnectionsCopy.externalBotDesktopCheckTitle,
            UnifiedConnectionsCopy.externalBotStatusTitle,
            UnifiedConnectionsCopy.externalBotCatalogTitle,
            UnifiedConnectionsCopy.externalBotMobileListUnavailableNote,
            UnifiedConnectionsCopy.capabilityUnknownSummary,
            UnifiedConnectionsCopy.gmailCatalogCapability,
            UnifiedConnectionsCopy.threadsCatalogCapability,
            UnifiedConnectionsCopy.capabilitiesIdleTitle,
            UnifiedConnectionsCopy.capabilitiesMissingChannelTitle,
            UnifiedConnectionsCopy.externalBotPairingEnabledLabel,
            UnifiedConnectionsCopy.externalBotPairingDisabledLabel,
            UnifiedConnectionsCopy.externalBotDefaultOffLabel,
            UnifiedConnectionsCopy.externalBotDefaultOnLabel,
            UnifiedConnectionsCopy.externalBotOneClickRevokeLabel,
            UnifiedConnectionsCopy.externalBotDesktopRevokeLabel,
            UnifiedConnectionsCopy.capabilitiesLoadingLabel,
            UnifiedConnectionsCopy.capabilitiesLoadErrorTitle,
            UnifiedConnectionsCopy.capabilitiesRetryLabel,
            UnifiedConnectionsCopy.mcpPolicyTitle,
            UnifiedConnectionsCopy.mcpDesktopOnlyInstallNote,
            summary.mcpScopeSummaryKo ?? "",
            summary.externalBotSecurityLocksLabelKo
        ] + summary.externalBotCatalogRows.map(\.statusLabelKo)
          + caps.channels.map { ChannelCapability.fromServer($0).summaryKo }

        for text in strings {
            for forbidden in UnifiedConnectionsCopy.forbiddenJargonTokens {
                XCTAssertFalse(
                    text.contains(forbidden),
                    "Unexpected jargon '\(forbidden)' in '\(text)'"
                )
            }
        }
    }

    func testCapabilitiesStateHelpersAndCatalogMergeUseServerData() throws {
        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(Self.serverFixtureJSON.utf8))
        let idle = UnifiedConnectionsCapabilitiesState.idle
        XCTAssertNil(idle.loadedValue)
        XCTAssertFalse(idle.isLoading)
        XCTAssertNil(idle.errorMessage)

        let loading = UnifiedConnectionsCapabilitiesState.loading
        XCTAssertTrue(loading.isLoading)
        XCTAssertNil(loading.loadedValue)

        let loaded = UnifiedConnectionsCapabilitiesState.loaded(caps)
        XCTAssertEqual(loaded.loadedValue, caps)
        XCTAssertFalse(loaded.isLoading)
        XCTAssertNil(loaded.errorMessage)

        let failed = UnifiedConnectionsCapabilitiesState.failed("서버 응답 실패")
        XCTAssertNil(failed.loadedValue)
        XCTAssertEqual(failed.errorMessage, "서버 응답 실패")

        let merged = UnifiedConnectionsCatalog.mergeChannels(
            [
                ConnectorHealthSummary(
                    id: "wa-1",
                    kind: "whatsapp",
                    label: "WhatsApp",
                    transportMode: "cloud_api",
                    state: "connected",
                    hasCredentials: true
                )
            ],
            serverCapabilities: caps
        )
        let whatsappRow = try XCTUnwrap(merged.first { $0.id == "wa-1" })
        XCTAssertTrue(whatsappRow.capability.canRead)
        XCTAssertTrue(whatsappRow.capability.canSend)
        XCTAssertTrue(whatsappRow.requiresSendApprovalNote)

        let linkedinPlaceholder = try XCTUnwrap(merged.first { $0.kind == "linkedin" })
        XCTAssertFalse(linkedinPlaceholder.capability.canRead)
        XCTAssertTrue(linkedinPlaceholder.capability.canSend)
        XCTAssertEqual(linkedinPlaceholder.capability.summaryKo, "수신 미지원 · 승인 후 발송")

        let gmailPlaceholder = try XCTUnwrap(merged.first { $0.kind == "gmail" })
        XCTAssertTrue(gmailPlaceholder.isCatalogPlaceholder)
        XCTAssertFalse(gmailPlaceholder.capability.canSend)
        XCTAssertFalse(gmailPlaceholder.capability.requiresApprovalForSend)
        XCTAssertFalse(gmailPlaceholder.requiresSendApprovalNote)
        XCTAssertEqual(gmailPlaceholder.capability.summaryKo, UnifiedConnectionsCopy.gmailCatalogCapability)

        let threadsPlaceholder = try XCTUnwrap(merged.first { $0.kind == "threads" })
        XCTAssertTrue(threadsPlaceholder.isCatalogPlaceholder)
        XCTAssertFalse(threadsPlaceholder.capability.canSend)
        XCTAssertFalse(threadsPlaceholder.capability.requiresApprovalForSend)
        XCTAssertFalse(threadsPlaceholder.requiresSendApprovalNote)
        XCTAssertEqual(threadsPlaceholder.capability.summaryKo, UnifiedConnectionsCopy.threadsCatalogCapability)
    }

    func testPerAccountScopesGateGmailAndThreadsSendApprovalNotes() throws {
        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(Self.serverFixtureJSON.utf8))

        let gmailNoScope = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "g-none",
                kind: "gmail",
                label: "Gmail Empty",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                scopes: []
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(gmailNoScope.capability.canSend)
        XCTAssertFalse(gmailNoScope.capability.requiresApprovalForSend)
        XCTAssertTrue(gmailNoScope.capability.readOnlyMode)
        XCTAssertEqual(gmailNoScope.capability.summaryKo, "읽기 전용")
        XCTAssertFalse(gmailNoScope.requiresSendApprovalNote)

        let gmailReadOnly = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "g-ro",
                kind: "gmail",
                label: "Gmail Read",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                scopes: ["https://www.googleapis.com/auth/gmail.readonly"]
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(gmailReadOnly.capability.canSend)
        XCTAssertFalse(gmailReadOnly.capability.requiresApprovalForSend)
        XCTAssertTrue(gmailReadOnly.capability.readOnlyMode)
        XCTAssertEqual(gmailReadOnly.capability.summaryKo, "읽기 전용")
        XCTAssertFalse(gmailReadOnly.requiresSendApprovalNote)

        for sendScope in [
            "https://mail.google.com/",
            "https://www.googleapis.com/auth/gmail.send",
            "https://www.googleapis.com/auth/gmail.modify",
            " HTTPS://WWW.GOOGLEAPIS.COM/AUTH/GMAIL.SEND "
        ] {
            let gmailSendable = UnifiedChannelRowModel(
                summary: ConnectorHealthSummary(
                    id: "g-send",
                    kind: "gmail",
                    label: "Gmail Send",
                    transportMode: "oauth_polling",
                    state: "connected",
                    hasCredentials: true,
                    scopes: ["https://www.googleapis.com/auth/gmail.readonly", sendScope]
                ),
                serverCapabilities: caps
            )
            XCTAssertTrue(gmailSendable.capability.canSend, "Expected sendable for \(sendScope)")
            XCTAssertTrue(gmailSendable.requiresSendApprovalNote, "Expected approval note for \(sendScope)")
        }

        let threadsNoScope = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "t-none",
                kind: "threads",
                label: "Threads Empty",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                scopes: []
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(threadsNoScope.capability.canSend)
        XCTAssertTrue(threadsNoScope.capability.readOnlyMode)
        XCTAssertEqual(threadsNoScope.capability.summaryKo, "읽기 전용")
        XCTAssertFalse(threadsNoScope.requiresSendApprovalNote)

        let threadsBasic = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "t-basic",
                kind: "threads",
                label: "Threads Basic",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                scopes: ["threads_basic"]
            ),
            serverCapabilities: caps
        )
        XCTAssertFalse(threadsBasic.capability.canSend)
        XCTAssertTrue(threadsBasic.capability.readOnlyMode)
        XCTAssertEqual(threadsBasic.capability.summaryKo, "읽기 전용")
        XCTAssertFalse(threadsBasic.requiresSendApprovalNote)

        let threadsPublish = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "t-pub",
                kind: "threads",
                label: "Threads Publish",
                transportMode: "oauth_rest",
                state: "connected",
                hasCredentials: true,
                scopes: ["threads_basic", "THREADS_CONTENT_PUBLISH"]
            ),
            serverCapabilities: caps
        )
        XCTAssertTrue(threadsPublish.capability.canSend)
        XCTAssertTrue(threadsPublish.requiresSendApprovalNote)
    }

    func testMissingCapabilitiesAndReadOnlyModeFlagFailClosed() throws {
        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(Self.serverFixtureJSON.utf8))
        let gmailWithoutCaps = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "g-nil",
                kind: "gmail",
                label: "Gmail",
                transportMode: "oauth_polling",
                state: "connected",
                hasCredentials: true,
                scopes: ["https://www.googleapis.com/auth/gmail.send"]
            ),
            serverCapabilities: nil
        )
        XCTAssertFalse(gmailWithoutCaps.isCapabilityConfirmed)
        XCTAssertFalse(gmailWithoutCaps.capability.canSend)
        XCTAssertFalse(gmailWithoutCaps.capability.requiresApprovalForSend)
        XCTAssertTrue(gmailWithoutCaps.capability.readOnlyMode)
        XCTAssertEqual(gmailWithoutCaps.capability.summaryKo, UnifiedConnectionsCopy.capabilityUnknownSummary)
        XCTAssertFalse(gmailWithoutCaps.requiresSendApprovalNote)

        let missingChannelCaps = ConnectionsCapabilities(
            channels: caps.channels.filter { $0.id != "slack" },
            mcp: caps.mcp,
            externalBots: caps.externalBots
        )
        let slackMissing = UnifiedChannelRowModel(
            summary: ConnectorHealthSummary(
                id: "s-miss",
                kind: "slack",
                label: "Slack",
                transportMode: "socket",
                state: "connected",
                hasCredentials: true
            ),
            serverCapabilities: missingChannelCaps
        )
        XCTAssertFalse(slackMissing.isCapabilityConfirmed)
        XCTAssertFalse(slackMissing.capability.canSend)
        XCTAssertFalse(slackMissing.capability.requiresApprovalForSend)
        XCTAssertTrue(slackMissing.capability.readOnlyMode)
        XCTAssertFalse(slackMissing.requiresSendApprovalNote)

        let contradictoryReadOnly = ChannelCapability.fromServer(
            ServerChannelCapability(
                id: "gmail",
                canReceive: true,
                canDraft: true,
                canSendAfterApproval: true,
                supportsSmtp: false,
                readOnlyMode: true,
                requiresDesktopSetup: true,
                supportsAutoIngest: false
            )
        )
        XCTAssertTrue(contradictoryReadOnly.readOnlyMode)
        XCTAssertFalse(contradictoryReadOnly.canDraft)
        XCTAssertFalse(contradictoryReadOnly.canSend)
        XCTAssertFalse(contradictoryReadOnly.requiresApprovalForSend)
        XCTAssertFalse(contradictoryReadOnly.isDraftOnly)
        XCTAssertEqual(contradictoryReadOnly.summaryKo, "읽기 전용")
    }

    func testRefreshPreservesLoadedStateAndCancellationNeverSticksLoading() throws {
        let caps = try DtoMapper.decodeConnectionsCapabilities(from: Data(Self.serverFixtureJSON.utf8))

        let initialPrevious = UnifiedConnectionsCapabilitiesState.idle
        XCTAssertEqual(initialPrevious.stateForLoadStart(), .loading)
        XCTAssertEqual(initialPrevious.stateAfterCancellation(), .idle)

        let loadingPrevious = UnifiedConnectionsCapabilitiesState.loading
        XCTAssertEqual(loadingPrevious.stateForLoadStart(), .loading)
        XCTAssertEqual(loadingPrevious.stateAfterCancellation(), .idle)

        let loadedPrevious = UnifiedConnectionsCapabilitiesState.loaded(caps)
        XCTAssertEqual(loadedPrevious.stateForLoadStart(), .loaded(caps))
        XCTAssertEqual(loadedPrevious.stateAfterCancellation(), .loaded(caps))

        let failedPrevious = UnifiedConnectionsCapabilitiesState.failed("오류")
        XCTAssertEqual(failedPrevious.stateForLoadStart(), .loading)
        XCTAssertEqual(failedPrevious.stateAfterCancellation(), .failed("오류"))

        XCTAssertTrue(UnifiedConnectionsCapabilitiesState.isCancellation(CancellationError()))
        XCTAssertTrue(UnifiedConnectionsCapabilitiesState.isCancellation(URLError(.cancelled)))
        XCTAssertFalse(UnifiedConnectionsCapabilitiesState.isCancellation(URLError(.timedOut)))
    }

    func testExternalConnectorStatusDTODecodesScopesWithEmptyFallback() throws {
        let withScopes = """
        {
          "id": "c-1",
          "kind": "gmail",
          "label": "Gmail",
          "transportMode": "oauth_polling",
          "state": "connected",
          "scopes": ["https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/gmail.send"]
        }
        """
        let dtoWith = try JSONDecoder().decode(ExternalConnectorStatusDTO.self, from: Data(withScopes.utf8))
        let mappedWith = DtoMapper.mapConnector(dtoWith)
        XCTAssertEqual(
            mappedWith.scopes,
            ["https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/gmail.send"]
        )

        let withoutScopes = """
        {
          "id": "c-2",
          "kind": "gmail",
          "label": "Gmail",
          "transportMode": "oauth_polling",
          "state": "connected"
        }
        """
        let dtoWithout = try JSONDecoder().decode(ExternalConnectorStatusDTO.self, from: Data(withoutScopes.utf8))
        let mappedWithout = DtoMapper.mapConnector(dtoWithout)
        XCTAssertEqual(mappedWithout.scopes, [])

        let legacySummaryJSON = """
        {
          "id": "c-3",
          "kind": "gmail",
          "label": "Gmail",
          "transportMode": "oauth_polling",
          "state": "connected",
          "hasCredentials": true,
          "boundBotCount": 1
        }
        """
        let legacySummary = try JSONDecoder().decode(ConnectorHealthSummary.self, from: Data(legacySummaryJSON.utf8))
        XCTAssertEqual(legacySummary.scopes, [])
    }
}
