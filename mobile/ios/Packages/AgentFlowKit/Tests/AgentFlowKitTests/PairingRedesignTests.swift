import AgentFlowDomain
import Foundation
import XCTest

final class PairingRedesignTests: XCTestCase {
    private let goldenHost = "https://macbookpro.tail64535c.ts.net"

    func testSasGoldenVectorMatchesDesktopFormula() {
        XCTAssertEqual(
            PairingSas.verificationCode(
                code: "afp_test_0123456789abcdef",
                host: goldenHost,
                environmentId: "env-test-1",
                scope: "mobile:standard"
            ),
            "9ED — CA4"
        )
    }

    func testSasNormalizesHostScopeAndWhitespace() {
        let expected = "9ED \u{2014} CA4"
        for host in [
            "https://macbookpro.tail64535c.ts.net/",
            "https://macbookpro.tail64535c.ts.net:443",
            "HTTPS://MacBookPro.Tail64535c.TS.NET",
            "  https://macbookpro.tail64535c.ts.net:443/  "
        ] {
            XCTAssertEqual(
                PairingSas.verificationCode(code: " afp_test_0123456789abcdef ", host: host, environmentId: " env-test-1 ", scope: "mobile:standard"),
                expected,
                host
            )
        }
        XCTAssertEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: goldenHost, environmentId: "env-test-1", scope: "anything-else"),
            expected,
            "an unknown scope hashes as mobile:standard"
        )
        XCTAssertNotEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: goldenHost, environmentId: "env-test-1", scope: "mobile:readonly"),
            expected
        )
        XCTAssertNotEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: "\(goldenHost):8443", environmentId: "env-test-1", scope: "mobile:standard"),
            expected,
            "a non-default port is part of the host"
        )
        XCTAssertEqual(PairingSas.normalizedHost("http://127.0.0.1:80/"), "http://127.0.0.1")
        XCTAssertEqual(PairingSas.normalizedHost("http://[::1]:4317"), "http://[::1]:4317")
        XCTAssertEqual(PairingSas.normalizedHost("https://macbookpro.tail64535c.ts.net./"), "https://macbookpro.tail64535c.ts.net.")
        XCTAssertEqual(
            PairingSas.verificationCode(code: "afp_test_0123456789abcdef", host: "https://macbookpro.tail64535c.ts.net.", environmentId: "env-test-1", scope: "mobile:standard"),
            "6CE \u{2014} 283"
        )
        XCTAssertNil(PairingSas.verificationCode(code: nil, host: goldenHost, environmentId: "env", scope: "mobile:standard"))
        XCTAssertNil(PairingSas.verificationCode(code: "   ", host: goldenHost, environmentId: "env", scope: "mobile:standard"))
    }

    func testSasForPayloadUsesQrValues() throws {
        let payload = try PairingUriParser.parse(
            "agentflow://pair?host=https://macbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&version=0.1.0&expiresAt=1893456000000"
        )
        XCTAssertEqual(PairingSas.verificationCode(for: payload), "9ED — CA4")
        let legacy = try PairingUriParser.parse(
            "afdesk-pair://v1?url=https://macbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&scope=mobile:standard"
        )
        XCTAssertEqual(PairingSas.verificationCode(for: legacy), "9ED — CA4")
    }

    func testParserReadsExpiresAtAsEpochMillisOrIso() throws {
        let millis = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=1893456000000")
        XCTAssertEqual(millis.expiresAt, Date(timeIntervalSince1970: 1_893_456_000))

        let iso = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=2030-01-01T00:00:00Z")
        XCTAssertEqual(iso.expiresAt, Date(timeIntervalSince1970: 1_893_456_000))

        let isoFractional = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=2030-01-01T00:00:00.500Z")
        XCTAssertEqual(isoFractional.expiresAt, Date(timeIntervalSince1970: 1_893_456_000.5))

        let garbage = try PairingUriParser.parse("agentflow://pair?host=https://desk.tail.ts.net&code=afp_1&env=e&expiresAt=soon")
        XCTAssertNil(garbage.expiresAt)

        let legacy = try PairingUriParser.parse("afdesk-pair://v1?url=https://desk.tail.ts.net&code=afp_1&env=e&scope=mobile:readonly")
        XCTAssertNil(legacy.expiresAt)
        XCTAssertEqual(legacy.scope, .readonly)
    }

    func testParserPrefersTailscaleHostThenUrlThenHostThenLan() throws {
        let tailscaleFirst = try PairingUriParser.parse(
            "agentflow://pair?host=https://other.tail.ts.net&tailscaleHost=https://desk.tail.ts.net&lanHost=http://192.168.1.2:4317&code=afp_1"
        )
        XCTAssertEqual(tailscaleFirst.primaryURL.absoluteString, "https://desk.tail.ts.net")

        let urlBeforeHost = try PairingUriParser.parse(
            "afdesk-pair://v1?url=https://url.tail.ts.net&host=https://host.tail.ts.net&code=afp_1"
        )
        XCTAssertEqual(urlBeforeHost.primaryURL.absoluteString, "https://url.tail.ts.net")

        let lanLast = try PairingUriParser.parse("agentflow://pair?lanHost=http://192.168.1.2:4317&code=afp_1")
        XCTAssertEqual(lanLast.primaryURL.absoluteString, "http://192.168.1.2:4317")
    }
}
