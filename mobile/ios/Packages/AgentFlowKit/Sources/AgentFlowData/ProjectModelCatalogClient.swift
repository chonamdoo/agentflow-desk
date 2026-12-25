import AgentFlowDomain
import Foundation

package struct ProjectModelCatalog: Decodable, Equatable, Sendable {
    package struct ProviderTarget: Equatable, Hashable, Sendable, Identifiable {
        package let id: String
        package let name: String

        package init(id: String, name: String) {
            self.id = id
            self.name = name
        }
    }

    package struct RefreshResult: Decodable, Equatable, Sendable {
        package struct ModelItem: Decodable, Equatable, Sendable {
            package let id: String?
            package let resolvedId: String?
            package let label: String?
            package let efforts: [String]?

            package init(
                id: String? = nil,
                resolvedId: String? = nil,
                label: String? = nil,
                efforts: [String]? = nil
            ) {
                self.id = id
                self.resolvedId = resolvedId
                self.label = label
                self.efforts = efforts
            }
        }

        package let id: String
        package let models: [ModelItem]
        package let status: String
        package let error: String?
        package let fetchedAt: String?

        package init(
            id: String,
            models: [ModelItem],
            status: String,
            error: String? = nil,
            fetchedAt: String? = nil
        ) {
            self.id = id
            self.models = models
            self.status = status
            self.error = error
            self.fetchedAt = fetchedAt
        }
    }

    package struct Choice: Hashable, Sendable {
        package let provider: String
        package let providerName: String
        package let model: String
        package let label: String
        package let efforts: [String]
    }

    package struct Gap: Hashable, Sendable, Identifiable {
        package let id: String
        package let name: String
        package let reason: String
    }

    package let choices: [Choice]
    package let gaps: [Gap]
    package let providers: [ProviderTarget]

    private struct Snapshot: Decodable {
        struct Descriptor: Decodable {
            let id: String?
            let displayName: String?
            let enabled: Bool?
            let modelRefresh: String?
        }

        struct Runner: Decodable {
            let providers: [Entry]?
        }

        struct Entry: Decodable {
            struct Capabilities: Decodable {
                let discoveryStatus: String?
                let discoveryError: String?
            }

            let id: String?
            let displayName: String?
            let capabilities: Capabilities?
            let models: [RefreshResult.ModelItem]?
        }

        let providers: [Descriptor]?
        let runner: Runner?
    }

    private init(choices: [Choice], gaps: [Gap], providers: [ProviderTarget]) {
        self.choices = choices
        self.gaps = gaps
        self.providers = providers
    }

    package init(from decoder: Decoder) throws {
        let snapshot = try Snapshot(from: decoder)
        let entries = snapshot.runner?.providers ?? []
        let descriptors = snapshot.providers ?? []
        var seen = Set<String>()
        let ids = (descriptors.compactMap(\.id) + entries.compactMap(\.id)).filter { seen.insert($0).inserted }
        var choices: [Choice] = []
        var gaps: [Gap] = []
        var providers: [ProviderTarget] = []
        for id in ids {
            let descriptor = descriptors.first { $0.id == id }
            let entry = entries.first { $0.id == id }
            let name = descriptor?.displayName ?? entry?.displayName ?? id
            let listed = Self.choices(provider: id, name: name, models: entry?.models ?? [])
            if descriptor?.enabled == false {
                gaps.append(Gap(id: id, name: name, reason: "연결된 컴퓨터에서 꺼 둔 프로바이더입니다."))
            } else {
                providers.append(ProviderTarget(id: id, name: name))
                if listed.isEmpty {
                    gaps.append(
                        Gap(
                            id: id,
                            name: name,
                            reason: Self.reason(
                                status: entry?.capabilities?.discoveryStatus,
                                error: entry?.capabilities?.discoveryError,
                                refreshedByHand: descriptor?.modelRefresh == "manual"
                            )
                        )
                    )
                } else {
                    choices += listed
                }
            }
        }
        self.choices = choices
        self.gaps = gaps
        self.providers = providers
    }

    package init(conversationModels: [ComposerModel]) {
        var seen = Set<[String]>()
        choices = conversationModels.filter { seen.insert([$0.provider, $0.model]).inserted }.map {
            Choice(provider: $0.provider, providerName: $0.providerLabel ?? $0.provider, model: $0.model, label: $0.label, efforts: $0.efforts)
        }
        gaps = []
        var seenProviders = Set<String>()
        providers = choices.compactMap { choice in
            seenProviders.insert(choice.provider).inserted
                ? ProviderTarget(id: choice.provider, name: choice.providerName)
                : nil
        }
    }

    package func applying(_ refreshed: RefreshResult) -> ProjectModelCatalog {
        guard refreshed.status != "failed" else { return self }
        let name = providers.first { $0.id == refreshed.id }?.name
            ?? choices.first { $0.provider == refreshed.id }?.providerName
            ?? gaps.first { $0.id == refreshed.id }?.name
            ?? refreshed.id
        let updated = Self.choices(provider: refreshed.id, name: name, models: refreshed.models)
        var nextChoices: [Choice] = []
        var inserted = false
        for existing in choices {
            if existing.provider == refreshed.id {
                if !inserted {
                    nextChoices += updated
                    inserted = true
                }
            } else {
                nextChoices.append(existing)
            }
        }
        if !inserted { nextChoices += updated }
        var nextGaps = gaps.filter { $0.id != refreshed.id }
        if updated.isEmpty {
            nextGaps.append(
                Gap(
                    id: refreshed.id,
                    name: name,
                    reason: Self.reason(status: refreshed.status, error: refreshed.error, refreshedByHand: false)
                )
            )
        }
        let nextProviders = providers.contains { $0.id == refreshed.id }
            ? providers
            : providers + [ProviderTarget(id: refreshed.id, name: name)]
        return ProjectModelCatalog(choices: nextChoices, gaps: nextGaps, providers: nextProviders)
    }

    private static func choices(provider id: String, name: String, models items: [RefreshResult.ModelItem]) -> [Choice] {
        var seen = Set<String>()
        return items.compactMap { item in
            let known = [item.resolvedId, item.id].compactMap { $0 }.first { !$0.isEmpty }
            guard let model = known, seen.insert(model).inserted else {
                return nil
            }
            return Choice(provider: id, providerName: name, model: model, label: item.label ?? model, efforts: item.efforts ?? [])
        }
    }

    private static func reason(status: String?, error: String?, refreshedByHand: Bool) -> String {
        switch status {
        case "pending":
            return refreshedByHand
                ? "연결된 컴퓨터가 아직 모델 목록을 읽지 않았습니다. 컴퓨터에서 모델을 다시 불러온 뒤 다시 열어 주세요."
                : "모델 목록을 아직 읽는 중입니다. 잠시 뒤 다시 열어 주세요."
        case "failed":
            let text = error ?? ""
            let detail = text.isEmpty ? "" : " (\(text))"
            return "연결된 컴퓨터가 모델 목록을 읽지 못했습니다.\(detail)"
        default:
            return "연결된 컴퓨터가 이 프로바이더의 모델 목록을 주지 않습니다."
        }
    }

    package func keeping(_ choice: Choice?) -> Choice? {
        choice.flatMap { choices.contains($0) ? $0 : nil }
    }
}

extension WorkspaceClient {
    package func projectModelCatalog(conversation: String?) async throws -> ProjectModelCatalog {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: false)
        return try await profiles.executeIsolated(context: context) { bound in
            guard let conversation else {
                return try await api.get(baseURL: bound.profile.baseURL, path: "/api/snapshot", bearerToken: bound.token)
            }
            guard let session = RemoteHostProfile.encodePathSegment(conversation) else {
                throw DomainError.invalidInput("대상을 확인하세요.")
            }
            let listed: ComposerCatalogDTO = try await api.get(
                baseURL: bound.profile.baseURL, path: "/api/sessions/\(session)/chat-models", bearerToken: bound.token
            )
            return ProjectModelCatalog(conversationModels: listed.models)
        }
    }

    package func refreshModels(_ providerId: String) async throws -> ProjectModelCatalog.RefreshResult {
        let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
        return try await profiles.executeIsolated(context: context) { bound in
            guard let provider = RemoteHostProfile.encodePathSegment(providerId) else {
                throw DomainError.invalidInput("대상을 확인하세요.")
            }
            return try await api.post(
                baseURL: bound.profile.baseURL,
                path: "/api/providers/\(provider)/refresh-models",
                body: EmptyBody(),
                bearerToken: bound.token
            )
        }
    }
}
