import AgentFlowDomain
import Foundation
import XCTest

final class TailscalePairingTests: XCTestCase {
    func testTailscaleCGNATRangeAndMagicDNSClassification() {
        XCTAssertTrue(TailscaleAddressClassifier.isTailscaleCGNATIPv4("100.64.0.1"))
        XCTAssertTrue(TailscaleAddressClassifier.isTailscaleCGNATIPv4("100.100.100.100"))
        XCTAssertTrue(TailscaleAddressClassifier.isTailscaleCGNATIPv4("100.127.255.254"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleCGNATIPv4("100.63.255.255"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleCGNATIPv4("100.128.0.1"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleCGNATIPv4("192.168.1.20"))

        XCTAssertTrue(TailscaleAddressClassifier.isTailscaleMagicDNS("studio.tail91a.ts.net"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleMagicDNS(".ts.net"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleMagicDNS("ts.net"))
        XCTAssertFalse(TailscaleAddressClassifier.isTailscaleMagicDNS("example.com"))

        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "box.tail.ts.net"), .tailscaleMagicDNS)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "100.72.5.9"), .tailscaleCGNAT)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "192.168.1.25"), .lan)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "10.0.0.4"), .lan)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "172.16.4.2"), .lan)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "127.0.0.1"), .loopback)
        XCTAssertEqual(TailscaleAddressClassifier.classify(host: "desk.example.org"), .external)
    }

    func testPairingUriParserAcceptsAgentflowPairAndLegacyAfdeskScheme() throws {
        let uri = "agentflow://pair?host=https://desk.tail91a.ts.net&tailscaleHost=https://desk.tail91a.ts.net&lanHost=http://192.168.1.20:4317&token=cds_secret123&version=0.7.10&agUiTemplate=/api/ag-ui/bots/{botId}/stream&scope=mobile:standard"
        let payload = try PairingUriParser.parse(uri)
        XCTAssertEqual(payload.primaryURL.absoluteString, "https://desk.tail91a.ts.net")
        XCTAssertEqual(payload.preferredTransport, .tailscaleMagicDNS)
        XCTAssertEqual(payload.bearerToken, "cds_secret123")
        XCTAssertEqual(payload.lanHost, "http://192.168.1.20:4317")
        XCTAssertEqual(payload.version, "0.7.10")
        XCTAssertEqual(payload.scope, .standard)
        XCTAssertEqual(payload.agUiStreamTemplate, "/api/ag-ui/bots/{botId}/stream")

        let legacy = "afdesk-pair://v1?url=https://box.tail.ts.net&code=afp_abc999&env=host-uuid-1&scope=mobile:readonly"
        let legacyPayload = try PairingUriParser.parse(legacy)
        XCTAssertEqual(legacyPayload.primaryURL.absoluteString, "https://box.tail.ts.net")
        XCTAssertEqual(legacyPayload.pairingCode, "afp_abc999")
        XCTAssertEqual(legacyPayload.environmentId, "host-uuid-1")
        XCTAssertEqual(legacyPayload.scope, .readonly)
    }

    func testPairingUriParserRejectsInvalidOrCredentialMissingURIs() {
        XCTAssertThrowsError(try PairingUriParser.parse("https://desk.tail.ts.net")) { error in
            XCTAssertEqual(error as? PairingParseError, .unsupportedScheme("https"))
        }

        XCTAssertThrowsError(try PairingUriParser.parse("agentflow://pair?token=cds_abc")) { error in
            XCTAssertEqual(error as? PairingParseError, .missingHost)
        }

        XCTAssertThrowsError(try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net")) { error in
            XCTAssertEqual(error as? PairingParseError, .missingCredential)
        }
    }

    func testRemoteHostProfileBuildsAgUiStreamURL() throws {
        let profile = RemoteHostProfile(
            id: "desk-1",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        XCTAssertEqual(profile.transport, .tailscaleMagicDNS)
        XCTAssertEqual(
            profile.agUiStreamURL(botId: "bot-alpha", runId: "run-12")?.absoluteString,
            "https://desk.tail.ts.net/api/ag-ui/bots/bot-alpha/stream?runId=run-12"
        )
    }
}
