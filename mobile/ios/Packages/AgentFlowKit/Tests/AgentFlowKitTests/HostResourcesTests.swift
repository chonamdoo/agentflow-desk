@testable import AgentFlowData
@testable import AgentFlowDomain
import Foundation
import XCTest

final class HostResourcesTests: XCTestCase {
    func testHostStatusDecodingSupportsPresentOmittedAndEmptyServers() throws {
        let legacyJSON = """
        {"mode":"normal","headlessHost":true,"canResume":false,"instanceId":"inst-legacy"}
        """
        let legacyDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(legacyJSON.utf8))
        let legacyStatus = try QaDtoMapper.mapHostStatus(legacyDto)
        XCTAssertNil(legacyStatus.hostResources)
        XCTAssertNil(legacyStatus.servers)

        let fullJSON = """
        {
          "mode":"normal",
          "headlessHost":false,
          "canResume":false,
          "instanceId":"inst-full",
          "hostResources":{
            "hostName":"맥북",
            "cpuCores":8,
            "loadAvg1m":7.5,
            "cpuBusyRatio":0.94,
            "overloaded":true,
            "pressureKind":"cpu",
            "memoryTotalBytes":34359738368,
            "memoryUsedBytes":25769803776,
            "diskTotalBytes":500000000000,
            "diskFreeBytes":1500000000,
            "diskLow":true,
            "waitingTasksCount":2,
            "sampledAt":"2026-12-26T09:00:00Z"
          },
          "servers":[
            {"port":5173,"host":"localhost","url":"http://localhost:5173","label":"vite","source":"project","projectId":"p1"}
          ]
        }
        """
        let fullDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(fullJSON.utf8))
        let fullStatus = try QaDtoMapper.mapHostStatus(fullDto)
        XCTAssertEqual(fullStatus.hostResources?.hostName, "맥북")
        XCTAssertEqual(fullStatus.hostResources?.cpuCores, 8)
        XCTAssertEqual(fullStatus.servers?.count, 1)
        XCTAssertEqual(fullStatus.servers?.first?.port, 5173)

        let emptyServersJSON = """
        {"mode":"normal","headlessHost":false,"canResume":false,"instanceId":"inst-empty","servers":[]}
        """
        let emptyDto = try JSONDecoder().decode(HostStatusResponseDTO.self, from: Data(emptyServersJSON.utf8))
        let emptyStatus = try QaDtoMapper.mapHostStatus(emptyDto)
        XCTAssertEqual(emptyStatus.servers, [])
    }

    func testRealtimeParserPreservesOmittedServersVsExplicitEmptyArray() {
        let omittedFrame = """
        {
          "type":"events",
          "events":[
            {
              "type":"host.resources.changed",
              "payload":{
                "hostResources":{
                  "hostName":"남두맥",
                  "cpuCores":10,
                  "overloaded":true,
                  "pressureKind":"cpu",
                  "diskLow":false,
                  "waitingTasksCount":1,
                  "sampledAt":"2026-12-26T09:01:00Z"
                }
              }
            }
          ]
        }
        """
        let omittedEvents = HostResourcesRealtimeParser.parseEvents(from: Data(omittedFrame.utf8))
        XCTAssertEqual(omittedEvents.count, 1)
        guard case .changed(let omittedPayload) = omittedEvents[0] else {
            return XCTFail("Expected .changed event")
        }
        XCTAssertNil(omittedPayload.servers)
        XCTAssertEqual(omittedPayload.hostResources.hostName, "남두맥")

        let emptyFrame = """
        {
          "type":"host.resources.changed",
          "payload":{
            "hostResources":{
              "hostName":"남두맥",
              "cpuCores":10,
              "overloaded":false,
              "pressureKind":null,
              "diskLow":false,
              "waitingTasksCount":0,
              "sampledAt":"2026-12-26T09:02:00Z"
            },
            "servers":[]
          }
        }
        """
        let emptyEvents = HostResourcesRealtimeParser.parseEvents(from: Data(emptyFrame.utf8))
        XCTAssertEqual(emptyEvents.count, 1)
        guard case .changed(let emptyPayload) = emptyEvents[0] else {
            return XCTFail("Expected .changed event")
        }
        XCTAssertEqual(emptyPayload.servers, [])
    }

    func testServerOpenURLAllowsOnlyHttpAndHttps() {
        let valid = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(valid)?.absoluteString, "http://localhost:5173")

        let fallback = HostLocalServer(port: 3000, host: "127.0.0.1", url: "", label: "web", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(fallback)?.absoluteString, "http://127.0.0.1:3000")

        let ipv6 = HostLocalServer(port: 8080, host: "::1", url: "", label: "api", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.serverOpenURL(ipv6)?.absoluteString, "http://[::1]:8080")

        let unsafe = HostLocalServer(port: 0, host: "", url: "javascript:alert(1)", label: "bad", source: "project", projectId: "p1")
        XCTAssertNil(HostResourcesFormatter.serverOpenURL(unsafe))
    }

    func testLoopbackServerURLDetectionAndRemoteFiltering() {
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("localhost"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("LOCALHOST"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("localhost."))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("app.localhost"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("app.localhost."))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.0.0.1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.0.0.2"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("127.10.20.30"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("0.0.0.0"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("[::1]"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("0:0:0:0:0:0:0:0001"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::ffff:127.0.0.1"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("[::ffff:127.0.0.1]"))
        XCTAssertTrue(HostResourcesFormatter.isLoopbackHost("::ffff:7f00:1"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("::ffff:100.64.0.10"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("100.64.0.10"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("preview.example.ts.net"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("app.example.com"))
        XCTAssertFalse(HostResourcesFormatter.isLoopbackHost("localhost.example.com"))

        let localHost = HostLocalServer(port: 5173, host: "localhost", url: "http://localhost:5173", label: "vite", source: "project", projectId: "p1")
        let localIPv6Mapped = HostLocalServer(port: 8083, host: "[::ffff:127.0.0.1]", url: "http://[::ffff:127.0.0.1]:8083", label: "mapped", source: "project", projectId: "p1")
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localHost))
        XCTAssertNil(HostResourcesFormatter.remoteOpenURL(localIPv6Mapped))

        let remoteTailnet = HostLocalServer(port: 443, host: "mac.example.ts.net", url: "https://mac.example.ts.net:8443/app", label: "preview", source: "project", projectId: "p1")
        XCTAssertEqual(HostResourcesFormatter.remoteOpenURL(remoteTailnet)?.absoluteString, "https://mac.example.ts.net:8443/app")
    }

    func testSafeOpenURLRejectsUnsafeAndLoopbackHosts() {
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://github.com/org/repo/issues/101")?.absoluteString,
            "https://github.com/org/repo/issues/101"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://github.com/owner/repo/pull/1")?.absoluteString,
            "https://github.com/owner/repo/pull/1"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://8.8.8.8/docs")?.absoluteString,
            "https://8.8.8.8/docs"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("http://app.example.com:8080/path")?.absoluteString,
            "http://app.example.com:8080/path"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://100.64.0.10:8443")?.absoluteString,
            "https://100.64.0.10:8443"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://preview.example.ts.net")?.absoluteString,
            "https://preview.example.ts.net"
        )
        XCTAssertEqual(
            OverviewSummary.safeOpenURL("https://localhost.example.com")?.absoluteString,
            "https://localhost.example.com"
        )

        let rejected: [String?] = [
            nil,
            "",
            "javascript:alert(1)",
            "file:///etc/passwd",
            "data:text/html,<script>alert(1)</script>",
            " https://github.com/org/repo ",
            "https://github.com/org/repo\n",
            "https://bad url",
            "https://user:pass@github.com/org/repo",
            "https://@github.com/org/repo",
            "https://github.com@127.0.0.1",
            "http://localhost:5173",
            "http://LOCALHOST:5173",
            "http://localhost.:5173",
            "http://app.localhost:5173",
            "http://app.localhost.:5173",
            "http://127.0.0.1:8080",
            "http://127.0.0.2:8080",
            "http://127.255.255.254:8080",
            "http://127.1:8080",
            "http://127.1.:8080",
            "http://127.0.1:8080",
            "http://2130706433:8080",
            "http://0x7f000001:8080",
            "http://0177.0.0.1:8080",
            "http://0:8080",
            "http://0.0.0.0:8080",
            "http://127.0.0.1%00.example.com",
            "http://[::1]:3000",
            "http://[0:0:0:0:0:0:0:1]:3000",
            "http://[0:0:0:0:0:0:0:0001]:3000",
            "http://[::]:3000",
            "http://[::ffff:127.0.0.1]:3000",
            "http://[::ffff:127.0.0.2]:3000",
            "http://[::ffff:7f00:1]:3000",
            "http://[::ffff:0.0.0.0]:3000",
            "http://[::1%25lo0]:3000",
            "http://[fe80::1%25en0]:3000"
        ]
        for raw in rejected {
            XCTAssertNil(OverviewSummary.safeOpenURL(raw), "Expected nil for \(String(describing: raw))")
        }
    }
}
