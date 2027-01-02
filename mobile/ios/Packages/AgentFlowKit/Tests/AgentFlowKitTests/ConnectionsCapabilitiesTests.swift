@testable import AgentFlowData
import AgentFlowDomain
@testable import AgentFlowFeatures
import Foundation
import XCTest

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
          "id": "slack",
          "canReceive": true,
          "canDraft": true,
          "canSendAfterApproval": true,
          "supportsSmtp": false,
          "readOnlyMode": false,
          "requiresDesktopSetup": true,
          "supportsAutoIngest": false
        }
      ],
      "mcp": {
        "scopeModes": ["all_allowed_bots"],
        "desktopOnlyInstall": true
      },
      "externalBots": {
        "pairingSupported": false,
        "optInDefaultOff": true,
        "fixedSecurityLocks": ["read_only"],
        "oneClickRevoke": true,
        "catalog": [{ "id": "muse_ai", "status": "planned" }]
      }
    }
    """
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
}
