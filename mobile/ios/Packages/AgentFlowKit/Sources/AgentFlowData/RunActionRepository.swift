import AgentFlowAGUI
import AgentFlowDomain
import Foundation

struct AfActRequestDTO: Encodable, Sendable {
    let project: String
    let run: String
    let op: String
    let index: Int
    let actionKey: String?
    let choice: String?
    let choiceKey: String?
    let text: String?

    init(project: String, run: String, action: RunAction, answer: RunActionAnswer) {
        self.project = project
        self.run = run
        op = action.op
        index = action.index
        actionKey = action.actionKey
        choice = answer.choice?.label
        choiceKey = answer.choice?.choiceKey
        text = answer.text
    }

    enum CodingKeys: String, CodingKey {
        case project, run, op, index, choice, text
        case actionKey = "action_key"
        case choiceKey = "choice_key"
    }
}

enum RunActionMapper {
    private static let ops: Set<String> = ["approve", "spec_approve", "spec_confirm", "decide"]
    private static let textAnswerArgv: [String?] = [
        "decision", "answer", "--worktree", nil, "--run", nil, "--id", nil, "--text-stdin"
    ]

    static func map(_ actions: [[String: JsonValue]]) -> [RunAction] {
        actions.enumerated().compactMap { index, action in
            guard let op = filledText(action["op"]) else { return nil }
            return RunAction(
                index: index,
                op: op,
                label: filledText(action["label"]) ?? op,
                actionKey: actionKey(action),
                question: filledText(action["question"]),
                choices: (action["choices"]?.arrayValue ?? []).compactMap(choice),
                takesText: filledText(action["input"]) == "text"
            )
        }
    }

    static func target(_ body: [String: JsonValue]?, action: [String: JsonValue]?) -> RunActionTarget? {
        guard let body, let project = filledText(body["project"]), let run = filledText(body["run"]),
              let op = filledText(body["op"]), let key = filledText(body["action_key"]),
              case .int(let index)? = body["index"], let position = Int(exactly: index) else { return nil }
        return RunActionTarget(
            project: project,
            run: run,
            action: RunAction(index: position, op: op, label: filledText(action?["label"]) ?? op, actionKey: key)
        )
    }

    static func actionKey(_ action: [String: JsonValue]) -> String? {
        guard let op = filledText(action["op"]), ops.contains(op),
              let approvalId = optional(action["approval_id"], isText),
              let token = optional(action["token"], isText),
              let rev = optional(action["rev"], isNumber),
              let decision = optional(action["decision"], { filledText($0) != nil }),
              let argv = optional(action["argv"], isArgv),
              let input = optional(action["input"], { $0 == .string("text") }),
              (op == "decide" ? decision : argv) != .null else { return nil }
        let identity = [.string(op), approvalId, token, rev, decision, argv]
        if input == .null { return json(identity) }
        guard op == "decide", isTextAnswer(argv) else { return nil }
        return json(identity + [input])
    }

    private static func choice(_ value: JsonValue) -> RunActionChoice? {
        guard case .object(let choice) = value, let label = filledText(choice["label"]),
              let chosen = optional(choice["value"], isText),
              let argv = choice["argv"], isArgv(argv),
              let key = json([.string(label), chosen, argv]) else { return nil }
        return RunActionChoice(label: label, choiceKey: key)
    }

    private static func json(_ values: [JsonValue]) -> String? {
        let encoder = JSONEncoder()
        encoder.outputFormatting = .withoutEscapingSlashes
        return (try? encoder.encode(values)).map { String(decoding: $0, as: UTF8.self) }
    }

    private static func optional(_ value: JsonValue?, _ isValid: (JsonValue) -> Bool) -> JsonValue? {
        guard let value, value != .null else { return .null }
        return isValid(value) ? value : nil
    }

    private static func filledText(_ value: JsonValue?) -> String? {
        guard case .string(let text)? = value, !text.isEmpty else { return nil }
        return text
    }

    private static func isText(_ value: JsonValue) -> Bool {
        if case .string = value { return true }
        return false
    }

    private static func isNumber(_ value: JsonValue) -> Bool {
        switch value {
        case .int, .double: return true
        default: return false
        }
    }

    private static func isArgv(_ value: JsonValue) -> Bool {
        guard case .array(let words) = value, !words.isEmpty else { return false }
        return words.allSatisfy { filledText($0) != nil }
    }

    private static func isTextAnswer(_ argv: JsonValue) -> Bool {
        guard case .array(let words) = argv, words.count == textAnswerArgv.count else { return false }
        return zip(words, textAnswerArgv).allSatisfy { word, expected in
            expected == nil || filledText(word) == expected
        }
    }
}

struct RunActionClient: Sendable {
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore

    func perform(project: String, run: String, action: RunAction, answer: RunActionAnswer) async throws -> ActionResult {
        try await profiles.executeIsolated { context in
            do {
                let result: AfOperationResultDTO = try await api.post(
                    baseURL: context.profile.baseURL,
                    path: "/api/af/act",
                    body: AfActRequestDTO(project: project, run: run, action: action, answer: answer),
                    bearerToken: context.token
                )
                return ActionResult(exitCode: result.code, stderr: result.stderr ?? "")
            } catch DomainError.serverRefused(let code, let message) {
                throw DomainError.serverRefused(
                    code: code, message: UserFacingCopy.refusalMessageKo(code: code, fallback: message)
                )
            }
        }
    }
}

extension LiveAgentFlowRepository {
    func approveRun(_ target: RunActionTarget, approvalId: String) async throws -> ApprovalOutcome {
        do {
            let result = try await RunActionClient(api: apiClient, profiles: profileStore).perform(
                project: target.project, run: target.run, action: target.action, answer: RunActionAnswer()
            )
            if result.afExit == .remoteUnreachable {
                return ApprovalOutcome(
                    approvalId: approvalId,
                    decision: .approve,
                    acceptedByServer: false,
                    refusalCode: "remote_unreachable",
                    message: "결과를 확인하고 있어요. 작업 화면에서 상태를 다시 확인해 주세요."
                )
            }
            let accepted = result.afExit == .completed || result.afExit == .cleanupPending
            return ApprovalOutcome(
                approvalId: approvalId,
                decision: .approve,
                acceptedByServer: accepted,
                refusalCode: accepted ? nil : result.afExit == .busy ? "busy" : "af_refused",
                message: accepted ? "접수했습니다. 다음 상태에서 반영됩니다." : "작업이 승인을 받지 않았어요. 작업 화면에서 상태를 확인해 주세요."
            )
        } catch DomainError.serverRefused(let code, let message) {
            return ApprovalOutcome(
                approvalId: approvalId, decision: .approve, acceptedByServer: false, refusalCode: code, message: message
            )
        }
    }
}
