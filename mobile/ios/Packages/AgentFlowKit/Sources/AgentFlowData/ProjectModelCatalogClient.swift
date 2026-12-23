import AgentFlowDomain
import Foundation

package struct ProjectModelCatalog: Decodable, Equatable, Sendable {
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

            struct Model: Decodable {
                let id: String?
                let resolvedId: String?
                let label: String?
                let efforts: [String]?
            }

            let id: String?
            let displayName: String?
            let capabilities: Capabilities?
            let models: [Model]?
        }

        let providers: [Descriptor]?
        let runner: Runner?
    }

    package init(from decoder: Decoder) throws {
        let snapshot = try Snapshot(from: decoder)
        let entries = snapshot.runner?.providers ?? []
        let descriptors = snapshot.providers ?? []
        var seen = Set<String>()
        let ids = (descriptors.compactMap(\.id) + entries.compactMap(\.id)).filter { seen.insert($0).inserted }
        var choices: [Choice] = []
        var gaps: [Gap] = []
        for id in ids {
            let descriptor = descriptors.first { $0.id == id }
            let entry = entries.first { $0.id == id }
            let name = descriptor?.displayName ?? entry?.displayName ?? id
            var models = Set<String>()
            let listed: [Choice] = (entry?.models ?? []).compactMap { item in
                let known = [item.resolvedId, item.id].compactMap { $0 }.first { !$0.isEmpty }
                guard let model = known, models.insert(model).inserted else {
                    return nil
                }
                return Choice(provider: id, providerName: name, model: model, label: item.label ?? model, efforts: item.efforts ?? [])
            }
            if descriptor?.enabled == false {
                gaps.append(Gap(id: id, name: name, reason: "연결된 컴퓨터에서 꺼 둔 프로바이더입니다."))
            } else if listed.isEmpty {
                gaps.append(Gap(id: id, name: name, reason: Self.reason(entry, refreshedByHand: descriptor?.modelRefresh == "manual")))
            } else {
                choices += listed
            }
        }
        self.choices = choices
        self.gaps = gaps
    }

    package init(conversationModels: [ComposerModel]) {
        var seen = Set<[String]>()
        choices = conversationModels.filter { seen.insert([$0.provider, $0.model]).inserted }.map {
            Choice(provider: $0.provider, providerName: $0.providerLabel ?? $0.provider, model: $0.model, label: $0.label, efforts: $0.efforts)
        }
        gaps = []
    }

    private static func reason(_ entry: Snapshot.Entry?, refreshedByHand: Bool) -> String {
        switch entry?.capabilities?.discoveryStatus {
        case "pending":
            return refreshedByHand
                ? "연결된 컴퓨터가 아직 모델 목록을 읽지 않았습니다. 컴퓨터에서 모델을 다시 불러온 뒤 다시 열어 주세요."
                : "모델 목록을 아직 읽는 중입니다. 잠시 뒤 다시 열어 주세요."
        case "failed":
            let error = entry?.capabilities?.discoveryError ?? ""
            let detail = error.isEmpty ? "" : " (\(error))"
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
}
