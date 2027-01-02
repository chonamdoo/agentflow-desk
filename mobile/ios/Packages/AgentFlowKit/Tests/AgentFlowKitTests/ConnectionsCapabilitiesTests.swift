@testable import AgentFlowData
import AgentFlowDomain
import Foundation
import XCTest

final class ConnectionsCapabilitiesTests: XCTestCase {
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
}
