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
}
