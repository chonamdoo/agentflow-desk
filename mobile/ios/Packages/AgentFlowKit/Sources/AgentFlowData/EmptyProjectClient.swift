import AgentFlowDomain
import Foundation

package enum EmptyProjectOutcome: Sendable, Equatable {
    case created(id: String)
    case refused(String)
    case unconfirmed(String?)
}

struct EmptyProjectReply: Decodable {
    struct Registration: Decodable {
        struct Project: Decodable { let id: String }
        let project: Project
    }

    let code: Int?
    let stderr: String?
    let timedOut: Bool?
    let registration: Registration?
    let error: ApiErrorEnvelope.Detail?

    static func outcome(status: Int, data: Data) -> EmptyProjectOutcome {
        let refusedByStatus = (400..<500).contains(status)
        guard let reply = try? JSONDecoder().decode(Self.self, from: data) else {
            return refusedByStatus ? .refused(unknownRefusal) : .unconfirmed(nil)
        }
        let output = present(reply.stderr)
        if reply.timedOut == true { return .unconfirmed(output) }
        if let error = reply.error {
            let reason = refusal(code: error.code, message: error.message)
            return status == 500 ? .unconfirmed(reason) : .refused(reason)
        }
        guard (200..<300).contains(status) else {
            return refusedByStatus ? .refused(output ?? unknownRefusal) : .unconfirmed(output)
        }
        guard let code = reply.code else { return .unconfirmed(output) }
        guard code == 0 else { return .refused(output ?? unknownRefusal) }
        guard let id = present(reply.registration?.project.id) else { return .unconfirmed(output) }
        return .created(id: id)
    }

    static func refusal(code: String?, message: String?) -> String {
        switch code {
        case "forbidden", "mobile_readonly":
            return "이 휴대폰에는 프로젝트를 만들 권한이 없어요. 보기 전용으로 연결했다면 컴퓨터에서 권한을 바꿔 다시 연결해 주세요."
        case "project_add_restricted":
            return "이 휴대폰은 정해진 프로젝트만 쓸 수 있어요. 새 프로젝트는 컴퓨터에서 추가해 주세요."
        case "invalid_project_name":
            return present(message) ?? "쓸 수 없는 이름이에요. 다른 이름을 적어 주세요."
        case "project_folder_exists":
            return present(message) ?? "같은 이름의 폴더가 이미 있어요. 다른 이름을 적어 주세요."
        case "project_folder_unavailable":
            return present(message) ?? "컴퓨터의 이 자리에 폴더를 만들 수 없어요."
        case "git_not_found":
            return present(message) ?? "컴퓨터에 Git이 없어요. Git을 설치한 뒤 다시 시도해 주세요."
        case "git_init_failed":
            return present(message) ?? "Git으로 새 프로젝트를 준비하지 못했어요."
        default:
            return present(message) ?? unknownRefusal
        }
    }

    private static let unknownRefusal = "컴퓨터가 요청을 받지 않았어요. 컴퓨터의 AgentFlow Desk를 확인해 주세요."

    private static func present(_ text: String?) -> String? {
        guard let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines), !trimmed.isEmpty else { return nil }
        return trimmed
    }
}

extension WorkspaceClient {
    package func createEmptyProject(name: String) async throws -> EmptyProjectOutcome {
        do {
            let context = try await profiles.boundRequestContext(for: host, requireWrite: true)
            return try await sendEmptyProject(name: name, context: context)
        } catch DomainError.serverRefused(let code, let message) {
            return .refused(EmptyProjectReply.refusal(code: code, message: message))
        }
    }

    private func sendEmptyProject(name: String, context: HostRequestContext) async throws -> EmptyProjectOutcome {
        do {
            return try await profiles.executeIsolated(context: context) { session in
                let reply = try await api.postRawAllowingStatuses(
                    baseURL: session.profile.baseURL, path: "/api/projects/empty",
                    body: ["name": name], bearerToken: session.token,
                    acceptedErrorStatuses: Set(400...599)
                )
                return EmptyProjectReply.outcome(status: reply.statusCode, data: reply.data)
            }
        } catch DomainError.transportFailure, DomainError.networkFailure, DomainError.keychainLocked, DomainError.noActiveProfile {
            return .unconfirmed(nil)
        }
    }
}
