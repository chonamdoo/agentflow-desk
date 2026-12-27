import AgentFlowDomain
import Foundation

public struct ProviderDescriptorDTO: Decodable, Sendable {
    public let id: String?
    public let displayName: String?
    public let aliases: [String]?
    public let loginCommand: String?
    public let capabilities: ProviderAccountCapabilities?
}

extension ProviderDirectory {
    public init(descriptors: [ProviderDescriptorDTO]?) {
        let entries: [ProviderEntry] = (descriptors ?? []).compactMap { descriptor in
            guard let id = descriptor.id?.trimmingCharacters(in: .whitespacesAndNewlines), !id.isEmpty else {
                return nil
            }
            let name = descriptor.displayName?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            let login = descriptor.loginCommand?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            return ProviderEntry(
                id: ProviderId(id),
                displayName: name.isEmpty ? id : name,
                aliases: descriptor.aliases ?? [],
                usesLogin: !login.isEmpty,
                supportsReadOnly: descriptor.capabilities?.readOnly
            )
        }
        self.init(entries, isReceived: true)
    }
}

private struct ProviderDirectoryEnvelopeDTO: Decodable {
    let providers: [ProviderDescriptorDTO]?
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
            return ProviderDirectory(descriptors: envelope.providers)
        }
    }
}
