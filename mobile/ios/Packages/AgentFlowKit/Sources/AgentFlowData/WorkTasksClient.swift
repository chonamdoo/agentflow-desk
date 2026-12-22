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
        let batchId: String?
    }

    let schema: String?
    let sessionId: String?
    let projectId: String?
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
            tasks: (tasks ?? []).map { $0.toDomain() },
            projectId: projectId ?? ""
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
            },
            batchId: filled(batchId)
        )
    }
}

struct OpenWorkTasksDTO: Decodable, Sendable {
    let tasks: [WorkTasksResponseDTO.Task]

    func toDomain() -> [WorkTask] { tasks.map { $0.toDomain() } }
}

struct ArchiveRequestDTO: Encodable, Sendable {
    let workTasks: OpenTasksChoice?
}

struct WorkTaskDetailDTO: Decodable, Sendable {
    struct Task: Decodable, Sendable {
        let id: String
    }

    struct Request: Decodable, Sendable {
        let id: String
        let type: String?
        let content: JsonValue?
    }

    struct Outcome: Decodable, Sendable {
        struct Choice: Decodable, Sendable {
            let id: String
        }

        let type: String?
        let title: String?
        let content: JsonValue?
        let choice: Choice?
    }

    let task: Task
    let request: Request?
    let result: Outcome?

    func toDomain(expectedTaskId: String) throws -> WorkTaskDetail {
        guard task.id == expectedTaskId else {
            throw DomainError.serverRefused(code: "invalid_response", message: "작업 내용을 확인할 수 없습니다. 다시 불러오세요.")
        }
        return WorkTaskDetail(
            taskId: task.id,
            requestId: request?.id,
            review: request.flatMap { WorkTaskReview(type: $0.type, content: $0.content) },
            context: request?.content?.objectValue?["context"]?.text,
            outcome: result.map {
                WorkTaskOutcome(
                    title: $0.title ?? "", review: WorkTaskReview(type: $0.type, content: $0.content), chosenId: $0.choice?.id
                )
            }
        )
    }
}

private extension JsonValue {
    var text: String? {
        guard case .string(let text) = self else { return nil }
        return text.contains { !$0.isWhitespace } ? text : nil
    }
}

private extension [String: JsonValue] {
    func isTextOrMissing(_ key: String) -> Bool {
        switch self[key] {
        case .string, .null, nil: true
        default: false
        }
    }

    var document: WorkDocument? {
        guard let format = self["format"]?.text.flatMap(WorkDocumentFormat.init(rawValue:)),
              let content = self["content"]?.text else { return nil }
        return WorkDocument(format: format, content: content)
    }
}

private extension WorkTaskReview {
    init?(type: String?, content: JsonValue?) {
        guard let content = content?.objectValue else { return nil }
        switch WorkTaskRequest.Kind(wire: type) {
        case .result:
            guard content.isTextOrMissing("summary") else { return nil }
            if let offered = content["options"] {
                guard let choices = Self.choices(offered) else { return nil }
                self = .choice(summary: content["summary"]?.text, choices: choices)
            } else {
                guard let document = content.document else { return nil }
                self = .approval(summary: content["summary"]?.text, document: document)
            }
        case .send, .sendCheck:
            guard let send = Self.send(content) else { return nil }
            self = .send(send)
        case .question, .unknown:
            return nil
        }
    }

    static func choices(_ offered: JsonValue) -> [WorkChoice]? {
        guard let items = offered.arrayValue else { return nil }
        let choices = items.compactMap { item -> WorkChoice? in
            guard let option = item.objectValue, let id = option["id"]?.text, let title = option["title"]?.text,
                  let document = option.document else { return nil }
            return WorkChoice(id: id, title: title, document: document)
        }
        guard !choices.isEmpty, choices.count == items.count, Set(choices.map(\.id)).count == choices.count else { return nil }
        return choices
    }

    static func send(_ content: [String: JsonValue]) -> WorkSend? {
        guard content.isTextOrMissing("subject"), content.isTextOrMissing("threadId"),
              let account = content["accountLabel"]?.text, let body = content["body"]?.text,
              let listed = content["recipients"]?.arrayValue else { return nil }
        let recipients = listed.compactMap(\.text)
        guard !recipients.isEmpty, recipients.count == listed.count else { return nil }
        return WorkSend(
            account: account, recipients: recipients, subject: content["subject"]?.text, body: body, threadId: content["threadId"]?.text
        )
    }
}

struct WorkPlansResponseDTO: Decodable, Sendable {
    struct Batch: Decodable, Sendable {
        struct Slice: Decodable, Sendable {
            let ref: String
            let task: String?
            let title: String?
            let completion: String?
            let dependsOn: [String]?
            let acceptanceCommand: String?
            let ownedPaths: [String]?
        }

        let batchId: String
        let slices: [Slice]?
    }

    let batches: [Batch]?

    func toDomain() -> [WorkPlan] {
        (batches ?? []).map { batch in
            let slices = batch.slices ?? []
            let titles = Dictionary(slices.map { ($0.ref, filled($0.title) ?? $0.ref) }, uniquingKeysWith: { first, _ in first })
            return WorkPlan(batchId: batch.batchId, items: slices.map { slice in
                WorkPlanItem(
                    ref: slice.ref,
                    title: titles[slice.ref] ?? slice.ref,
                    goal: filled(slice.task) ?? "",
                    completion: slice.completion ?? "checks",
                    after: (slice.dependsOn ?? []).map { titles[$0] ?? $0 },
                    check: filled(slice.acceptanceCommand),
                    files: slice.ownedPaths ?? []
                )
            })
        }
    }
}

private struct WorkTaskAnswerReceiptDTO: Decodable, Sendable {
    let ok: Bool?
    let requestId: String?
}

private extension WorkTaskAnswer {
    var wire: JsonValue {
        switch self {
        case .choose(let id):
            .object(["kind": .string("answer"), "answers": .object(["choice": .array([.string(id)])])])
        case .revise(let text):
            .object(["kind": .string("answer"), "answers": .object(["feedback": .array([.string(text)])])])
        case .approve:
            .object(["kind": .string("approval"), "decision": .string("allow_once")])
        case .deny(let message):
            .object(["kind": .string("approval"), "decision": .string("deny")].merging(
                message.map { ["message": .string($0)] } ?? [:], uniquingKeysWith: { first, _ in first }
            ))
        }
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

    package func workTaskDetail(sessionId: String, taskId: String) async throws -> WorkTaskDetail {
        let path = "/api/sessions/\(try segment(sessionId))/work-tasks/\(try segment(taskId))"
        let response: WorkTaskDetailDTO = try await execute { context in
            try await api.get(baseURL: context.profile.baseURL, path: path, bearerToken: context.token)
        }
        return try response.toDomain(expectedTaskId: taskId)
    }

    package func answerWorkTask(taskSessionId: String, requestId: String, answer: WorkTaskAnswer) async throws {
        let path = "/api/sessions/\(try segment(taskSessionId))/respond"
        let body: [String: JsonValue] = ["requestId": .string(requestId), "response": answer.wire]
        let receipt: WorkTaskAnswerReceiptDTO = try await execute(write: true) { context in
            try await api.post(baseURL: context.profile.baseURL, path: path, body: body, bearerToken: context.token)
        }
        guard receipt.ok == true, receipt.requestId == requestId else {
            throw DomainError.serverRefused(
                code: "invalid_response", message: "답이 저장됐는지 확인할 수 없습니다. 다시 불러오세요."
            )
        }
    }

    package func proposedWorkPlans(projectId: String) async throws -> [WorkPlan] {
        let path = "/api/projects/\(try segment(projectId))/swarm/batches"
        let response: WorkPlansResponseDTO = try await execute { context in
            try await api.get(
                baseURL: context.profile.baseURL, path: path,
                queryItems: [URLQueryItem(name: "state", value: "proposed")], bearerToken: context.token
            )
        }
        return response.toDomain()
    }
}
