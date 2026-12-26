import AgentFlowDomain
import Foundation

public struct HostResourcesSnapshotDTO: Decodable, Sendable {
    public let hostName: String?
    public let cpuCores: Int?
    public let loadAvg1m: Double?
    public let cpuBusyRatio: Double?
    public let overloaded: Bool?
    public let pressureKind: String?
    public let memoryTotalBytes: Int64?
    public let memoryUsedBytes: Int64?
    public let diskTotalBytes: Int64?
    public let diskFreeBytes: Int64?
    public let diskLow: Bool?
    public let waitingTasksCount: Int?
    public let sampledAt: String?
}

public struct HostLocalServerDTO: Decodable, Sendable {
    public let port: Int
    public let host: String
    public let url: String
    public let label: String?
    public let source: String
    public let projectId: String?
}

enum HostResourcesDtoMapper {
    static func mapSnapshot(_ dto: HostResourcesSnapshotDTO) -> HostResourcesSnapshot {
        HostResourcesSnapshot(
            hostName: dto.hostName,
            cpuCores: dto.cpuCores ?? 0,
            loadAvg1m: dto.loadAvg1m,
            cpuBusyRatio: dto.cpuBusyRatio,
            overloaded: dto.overloaded ?? false,
            pressureKind: dto.pressureKind,
            memoryTotalBytes: dto.memoryTotalBytes,
            memoryUsedBytes: dto.memoryUsedBytes,
            diskTotalBytes: dto.diskTotalBytes,
            diskFreeBytes: dto.diskFreeBytes,
            diskLow: dto.diskLow ?? false,
            waitingTasksCount: dto.waitingTasksCount ?? 0,
            sampledAt: dto.sampledAt ?? ""
        )
    }

    static func mapServer(_ dto: HostLocalServerDTO) -> HostLocalServer {
        HostLocalServer(
            port: dto.port,
            host: dto.host,
            url: dto.url,
            label: dto.label ?? "",
            source: dto.source,
            projectId: dto.projectId
        )
    }
}

public enum HostResourcesRealtimeParser {
    public static let eventType = "host.resources.changed"

    public static func parseEvents(from data: Data) -> [HostResourcesRealtimeEvent] {
        guard let root = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let frameType = (root["type"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines) else {
            return []
        }
        if frameType == "events", let envelopes = root["events"] as? [[String: Any]] {
            return envelopes.compactMap(parseSingleEvent)
        }
        return parseSingleEvent(root).map { [$0] } ?? []
    }

    private static func parseSingleEvent(_ envelope: [String: Any]) -> HostResourcesRealtimeEvent? {
        guard let type = (envelope["type"] as? String)?.trimmingCharacters(in: .whitespacesAndNewlines),
              type == eventType else {
            return nil
        }
        let payload = (envelope["payload"] as? [String: Any]) ?? envelope
        guard let resourcesObject = payload["hostResources"] as? [String: Any],
              let resourcesData = try? JSONSerialization.data(withJSONObject: resourcesObject),
              let snapshotDto = try? JSONDecoder().decode(HostResourcesSnapshotDTO.self, from: resourcesData) else {
            return nil
        }
        let mappedServers: [HostLocalServer]?
        if let rawServers = payload["servers"], !(rawServers is NSNull) {
            guard let serverArray = rawServers as? [[String: Any]],
                  let serversData = try? JSONSerialization.data(withJSONObject: serverArray),
                  let serverDtos = try? JSONDecoder().decode([HostLocalServerDTO].self, from: serversData) else {
                mappedServers = nil
                return .changed(
                    HostResourcesChangedPayload(
                        hostResources: HostResourcesDtoMapper.mapSnapshot(snapshotDto),
                        servers: mappedServers
                    )
                )
            }
            mappedServers = serverDtos.map(HostResourcesDtoMapper.mapServer)
        } else {
            mappedServers = nil
        }
        return .changed(
            HostResourcesChangedPayload(
                hostResources: HostResourcesDtoMapper.mapSnapshot(snapshotDto),
                servers: mappedServers
            )
        )
    }
}
