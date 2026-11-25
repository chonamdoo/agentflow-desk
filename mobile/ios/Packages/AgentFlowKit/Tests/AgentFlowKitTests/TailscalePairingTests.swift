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

    func testPairingUriParserRejectsExternalCleartextEndpointComponentsAndInvalidTemplates() {
        XCTAssertThrowsError(
            try PairingUriParser.parse("agentflow://pair?host=https://attacker.example&token=cds_abc")
        ) { error in
            XCTAssertEqual(error as? PairingParseError, .externalHostNotAllowed("attacker.example"))
        }

        XCTAssertThrowsError(
            try PairingUriParser.parse("agentflow://pair?host=http://8.8.8.8:4317&code=afp_123")
        ) { error in
            XCTAssertEqual(error as? PairingParseError, .externalHostNotAllowed("8.8.8.8"))
        }

        XCTAssertThrowsError(
            try PairingUriParser.parse("agentflow://pair?host=http://desk.tail.ts.net&code=afp_123")
        ) { error in
            XCTAssertEqual(error as? PairingParseError, .insecureSchemeRequiredHTTPS("http://desk.tail.ts.net"))
        }

        XCTAssertThrowsError(
            try PairingUriParser.parse("agentflow://pair?host=http://192.168.1.20:4317&token=cds_secret")
        ) { error in
            XCTAssertEqual(error as? PairingParseError, .insecureSchemeRequiredHTTPS("http://192.168.1.20:4317"))
        }

        XCTAssertThrowsError(
            try PairingUriParser.parse("agentflow://pair?host=http://100.64.10.20:4317&token=cds_secret")
        ) { error in
            XCTAssertEqual(error as? PairingParseError, .insecureSchemeRequiredHTTPS("http://100.64.10.20:4317"))
        }

        XCTAssertNoThrow(
            try PairingUriParser.parse("agentflow://pair?host=http://127.0.0.1:4317&token=cds_local")
        )

        for badHost in [
            "https://user:pass@desk.tail.ts.net",
            "https://desk.tail.ts.net?foo=bar",
            "https://desk.tail.ts.net#section"
        ] {
            let encoded = badHost.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? badHost
            XCTAssertThrowsError(
                try PairingUriParser.parse("agentflow://pair?host=\(encoded)&token=cds_abc")
            ) { error in
                XCTAssertEqual(error as? PairingParseError, .invalidEndpointComponents(badHost))
            }
        }

        for badTemplate in [
            "/api/ag-ui/../bots/{botId}/stream",
            "/api/ag-ui//bots/{botId}/stream",
            "/api/other/{botId}/stream",
            "https://evil.ts.net/api/ag-ui/bots/{botId}/stream"
        ] {
            let encoded = badTemplate.addingPercentEncoding(withAllowedCharacters: .urlQueryAllowed) ?? badTemplate
            XCTAssertThrowsError(
                try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&token=cds_abc&agUiTemplate=\(encoded)")
            ) { error in
                XCTAssertEqual(error as? PairingParseError, .invalidAgUiTemplate(badTemplate))
            }
        }
    }

    func testRemoteHostProfileBuildsAgUiStreamURLAndEncodesBotIdPathSegment() throws {
        let profile = RemoteHostProfile(
            id: "https://desk.tail.ts.net",
            label: "Desk",
            baseURL: try XCTUnwrap(URL(string: "https://desk.tail.ts.net"))
        )
        XCTAssertEqual(profile.transport, .tailscaleMagicDNS)
        XCTAssertEqual(
            profile.agUiStreamURL(botId: "bot-alpha", runId: "run-12")?.absoluteString,
            "https://desk.tail.ts.net/api/ag-ui/bots/bot-alpha/stream?runId=run-12"
        )

        let slashedURL = try XCTUnwrap(profile.agUiStreamURL(botId: "org/bot/1", runId: "run&x=1"))
        XCTAssertEqual(
            slashedURL.absoluteString,
            "https://desk.tail.ts.net/api/ag-ui/bots/org%2Fbot%2F1/stream?runId=run%26x%3D1"
        )
        XCTAssertFalse(slashedURL.absoluteString.contains("%252F"))
        XCTAssertNil(profile.agUiStreamURL(botId: "..", runId: nil))
        XCTAssertNil(profile.agUiStreamURL(botId: "", runId: nil))
    }
}
