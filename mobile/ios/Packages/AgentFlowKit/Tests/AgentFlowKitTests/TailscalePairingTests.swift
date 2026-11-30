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

    func testRedactedPairingSummaryNeverLeaksRawTokenOrCode() throws {
        let tokenSecret = "cds_super_secret_token_987654"
        let tokenURI = "agentflow://pair?host=https://desk.tail91a.ts.net&token=\(tokenSecret)&scope=mobile:standard"
        let tokenPayload = try PairingUriParser.parse(tokenURI)
        let tokenPending = PendingPairingConfirmation(rawURI: tokenURI, payload: tokenPayload, existingProfile: nil)
        XCTAssertEqual(tokenPending.redactedSummaryURI, "agentflow-pair://v1?host=https://desk.tail91a.ts.net")
        XCTAssertFalse(tokenPending.redactedSummaryURI.contains(tokenSecret))
        XCTAssertFalse(tokenPending.redactedSummaryURI.contains("token="))

        let codeSecret = "afp_secret_code_555"
        let codeURI = "afdesk-pair://v1?url=http://127.0.0.1:4317&code=\(codeSecret)&env=host-1&scope=mobile:readonly"
        let codePayload = try PairingUriParser.parse(codeURI)
        let codePending = PendingPairingConfirmation(rawURI: codeURI, payload: codePayload, existingProfile: nil)
        XCTAssertEqual(codePending.redactedSummaryURI, "agentflow-pair://v1?host=http://127.0.0.1:4317")
        XCTAssertFalse(codePending.redactedSummaryURI.contains(codeSecret))
        XCTAssertFalse(codePending.redactedSummaryURI.contains("code="))
    }

    func testManualPairingUriBuilderValidatesAndDetectsTokenVsCode() throws {
        let codeURI = try PairingUriParser.buildManualPairingURI(
            host: "https://desk.tail91a.ts.net",
            credential: "afp_123456"
        )
        let parsedCode = try PairingUriParser.parse(codeURI)
        XCTAssertEqual(parsedCode.primaryURL.absoluteString, "https://desk.tail91a.ts.net")
        XCTAssertEqual(parsedCode.pairingCode, "afp_123456")
        XCTAssertNil(parsedCode.bearerToken)
        XCTAssertNil(parsedCode.environmentId, "the environment id is read from the host, never invented")
        XCTAssertFalse(codeURI.contains("scope="), "the granted scope comes from the server response")

        let tokenURI = try PairingUriParser.buildManualPairingURI(
            host: "http://127.0.0.1:4317",
            credential: "cds_local_session_1"
        )
        let parsedToken = try PairingUriParser.parse(tokenURI)
        XCTAssertEqual(parsedToken.primaryURL.absoluteString, "http://127.0.0.1:4317")
        XCTAssertEqual(parsedToken.bearerToken, "cds_local_session_1")
        XCTAssertNil(parsedToken.pairingCode)

        XCTAssertThrowsError(try PairingUriParser.buildManualPairingURI(host: "   ", credential: "afp_1")) { error in
            XCTAssertEqual(error as? PairingParseError, .missingHost)
        }
        XCTAssertThrowsError(try PairingUriParser.buildManualPairingURI(host: "https://desk.tail.ts.net", credential: "")) { error in
            XCTAssertEqual(error as? PairingParseError, .missingCredential)
        }
        XCTAssertThrowsError(try PairingUriParser.buildManualPairingURI(host: "https://evil.example", credential: "afp_1")) { error in
            XCTAssertEqual(error as? PairingParseError, .externalHostNotAllowed("evil.example"))
        }
    }

    func testPairingCompletionGateRequiresBiometricsOnHardwareAndAllowsFallbackWithoutSecureEnclave() {
        XCTAssertFalse(
            PairingVerification.canCompletePairing(biometricRegistered: false, hardwareSecureEnclaveAvailable: true)
        )
        XCTAssertTrue(
            PairingVerification.canCompletePairing(biometricRegistered: true, hardwareSecureEnclaveAvailable: true)
        )
        XCTAssertTrue(
            PairingVerification.canCompletePairing(biometricRegistered: false, hardwareSecureEnclaveAvailable: false)
        )
        XCTAssertTrue(
            PairingVerification.canCompletePairing(biometricRegistered: true, hardwareSecureEnclaveAvailable: false)
        )
    }

    func testPairingUriParserHandlesSchemeLessIPv6LoopbackWithAndWithoutPort() throws {
        let withPort = try PairingUriParser.parse("agentflow://pair?host=[::1]:4317&token=cds_local_ipv6")
        XCTAssertEqual(withPort.primaryURL.absoluteString, "http://[::1]:4317")
        XCTAssertEqual(withPort.preferredTransport, .loopback)
        XCTAssertEqual(withPort.canonicalProfileId, "http://[::1]:4317")

        let bracketedOnly = try PairingUriParser.parse("agentflow://pair?host=[::1]&code=afp_ipv6")
        XCTAssertEqual(bracketedOnly.primaryURL.absoluteString, "http://[::1]")
        XCTAssertEqual(bracketedOnly.preferredTransport, .loopback)
        XCTAssertEqual(bracketedOnly.canonicalProfileId, "http://[::1]")

        let bareIPv6 = try PairingUriParser.parse("agentflow://pair?host=::1&code=afp_ipv6")
        XCTAssertEqual(bareIPv6.primaryURL.absoluteString, "http://[::1]")
        XCTAssertEqual(bareIPv6.preferredTransport, .loopback)

        let manualURI = try PairingUriParser.buildManualPairingURI(
            host: "[::1]:4317",
            credential: "cds_ipv6_tok"
        )
        let parsedManual = try PairingUriParser.parse(manualURI)
        XCTAssertEqual(parsedManual.primaryURL.absoluteString, "http://[::1]:4317")
        XCTAssertEqual(parsedManual.canonicalProfileId, "http://[::1]:4317")
    }
}
