import AgentFlowDomain
import Foundation

public struct ProviderDescriptorDTO: Decodable, Sendable {
    public let id: String?
    public let displayName: String?
    public let aliases: [String]?
    public let loginCommand: String?
    public let capabilities: ProviderAccountCapabilities?
}

public struct RunnerSnapshotDTO: Decodable, Sendable {
    public let providers: [RunnerProviderDTO]?
}

public struct RunnerProviderDTO: Decodable, Sendable {
    public let id: String?
    public let capabilities: RunnerCapabilitiesDTO?
}

public struct RunnerCapabilitiesDTO: Decodable, Sendable {
    public let liveTodoStream: Bool?
    public let liveSubagentStream: Bool?
}

extension ProviderDirectory {
    public init(descriptors: [ProviderDescriptorDTO]?, runner: RunnerSnapshotDTO? = nil) {
        let streams = Dictionary(
            (runner?.providers ?? []).compactMap { provider in
                provider.id.map { ($0.lowercased(), provider.capabilities) }
            },
            uniquingKeysWith: { first, _ in first }
        )
        let entries: [ProviderEntry] = (descriptors ?? []).compactMap { descriptor in
            guard let id = descriptor.id?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty else {
                return nil
            }
            let name = descriptor.displayName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let login = descriptor.loginCommand?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let live = streams[id.lowercased()] ?? nil
            func merged(_ listed: Bool?, _ running: Bool?) -> Bool? {
                listed == false || running == false ? false : listed ?? running
            }
            return ProviderEntry(
                id: ProviderId(id),
                displayName: name.isEmpty ? id : name,
                aliases: descriptor.aliases ?? [],
                usesLogin: !login.isEmpty,
                supportsReadOnly: descriptor.capabilities?.readOnly,
                liveTodoStream: merged(descriptor.capabilities?.liveTodoStream, live?.liveTodoStream),
                liveSubagentStream: merged(descriptor.capabilities?.liveSubagentStream, live?.liveSubagentStream)
            )
        }
        self.init(entries, isReceived: true)
    }
}

private struct ProviderDirectoryEnvelopeDTO: Decodable {
    let providers: [ProviderDescriptorDTO]?
    let runner: RunnerSnapshotDTO?
}

extension WorkspaceClient {
    package func providerDirectory() async throws -> ProviderDirectory {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { bound in
            let envelope: ProviderDirectoryEnvelopeDTO = try await api.get(
                baseURL: bound.profile.baseURL,
                path: "/api/snapshot",
                bearerToken: bound.token
            )
            return ProviderDirectory(descriptors: envelope.providers, runner: envelope.runner)
        }
    }
}
