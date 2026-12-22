import AgentFlowAGUI
import AgentFlowDomain
import Foundation

struct WorkTasksResponseDTO: Decodable, Sendable {
    struct Pm: Decodable, Sendable {
        let answerCount: Int?
    }

    struct Task: Decodable, Sendable {
        struct Dependency: Decodable, Sendable {
            let ref: String?
            let title: String?
        }

        struct Todo: Decodable, Sendable {
            let done: Int
            let total: Int
        }

        struct Request: Decodable, Sendable {
            struct Option: Decodable, Sendable {
                let id: String
                let title: String?
            }

            let id: String
            let type: String?
            let title: String?
            let options: [Option]?
        }

        let id: String
        let title: String?
        let status: String?
        let reason: String?
        let activity: String?
        let waitingFor: [Dependency]?
        let todo: Todo?
        let sessionId: String?
        let startedAt: FlexibleTimestamp?
        let endedAt: FlexibleTimestamp?
        let canResume: Bool?
        let request: Request?
    }

    let schema: String?
    let sessionId: String?
    let revision: String?
    let pm: Pm?
    let tasks: [Task]?

    func toDomain(expectedSessionId: String) throws -> WorkTaskBoard {
        guard schema == "desk-work-tasks/1", sessionId == expectedSessionId else {
            throw DomainError.serverRefused(code: "invalid_response", message: "작업 목록을 확인할 수 없습니다. 다시 불러오세요.")
        }
        return WorkTaskBoard(
            sessionId: expectedSessionId,
            revision: revision ?? "",
            pmAnswerCount: pm?.answerCount ?? 0,
            tasks: (tasks ?? []).map { $0.toDomain() }
        )
    }
}

private func filled(_ values: String?...) -> String? {
    values.lazy.compactMap { $0?.trimmingCharacters(in: .whitespacesAndNewlines) }.first { !$0.isEmpty }
}

private extension WorkTasksResponseDTO.Task {
    func toDomain() -> WorkTask {
        WorkTask(
            id: id,
            title: filled(title) ?? "제목 없는 작업",
            status: WorkTaskStatus(wire: status),
            reason: reason,
            activity: filled(activity),
            waitingFor: (waitingFor ?? []).compactMap { filled($0.title, $0.ref) },
            todoDone: todo?.done,
            todoTotal: todo?.total,
            sessionId: filled(sessionId),
            startedAt: startedAt?.date,
            endedAt: endedAt?.date,
            canResume: canResume ?? false,
            request: request.map { request in
                WorkTaskRequest(
                    id: request.id,
                    kind: WorkTaskRequest.Kind(wire: request.type),
                    title: filled(request.title) ?? "확인이 필요해요",
                    options: (request.options ?? []).map { SessionQuestionOption(id: $0.id, label: filled($0.title) ?? $0.id) }
                )
            }
        )
    }
}

extension WorkspaceClient: WorkTasksRepository {
    package func workTasks(sessionId: String) async throws -> WorkTaskBoard? {
        let path = "/api/sessions/\(try segment(sessionId))/work-tasks"
        do {
            let response: WorkTasksResponseDTO = try await execute { context in
                try await api.get(baseURL: context.profile.baseURL, path: path, bearerToken: context.token)
            }
            return try response.toDomain(expectedSessionId: sessionId)
        } catch DomainError.serverRefused(let code, _) where ["capability_unavailable", "work_tasks_not_found"].contains(code) {
            return nil
        }
    }

    package func resumeWorkTask(sessionId: String, taskId: String) async throws {
        let path = "/api/sessions/\(try segment(sessionId))/work-tasks/\(try segment(taskId))/resume"
        let _: JsonValue = try await execute(write: true) { context in
            try await api.post(
                baseURL: context.profile.baseURL, path: path, body: [String: JsonValue](), bearerToken: context.token
            )
        }
    }
}
