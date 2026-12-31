import Foundation

extension ProjectSessionState {
    public func acceptsQuestionInput(_ question: SessionUserQuestion) -> Bool {
        question.status == .pending
            && session?.isArchived != true
            && (questionPhases[question.requestId]?.acceptsInput ?? true)
    }

    mutating func replaceQuestions(with questions: [SessionUserQuestion]) {
        userQuestions = questions
        let pendingRequestIds = Set(questions.filter { $0.status == .pending }.map(\.requestId))
        questionDrafts = questionDrafts.filter { pendingRequestIds.contains($0.key) }
        questionPhases = questionPhases.filter { pendingRequestIds.contains($0.key) }
    }
}

extension ProjectSessionReducer {
    static func reduceQuestion(
        _ intent: ProjectSessionIntent,
        in state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        switch intent {
        case .toggleQuestionOption(let requestId, let questionId, let optionId):
            guard let question = Self.editableQuestion(in: next, requestId: requestId, questionId: questionId) else {
                return ReduceResult(state: next)
            }
            next.questionDrafts[requestId, default: SessionQuestionDraft()].toggle(optionId: optionId, in: question)
            return ReduceResult(state: next)

        case .updateQuestionText(let requestId, let questionId, let text):
            guard let question = Self.editableQuestion(in: next, requestId: requestId, questionId: questionId) else {
                return ReduceResult(state: next)
            }
            next.questionDrafts[requestId, default: SessionQuestionDraft()].setText(text, in: question)
            return ReduceResult(state: next)

        case .answerQuestion(let requestId):
            guard let item = next.userQuestions.first(where: { $0.requestId == requestId }),
                  next.acceptsQuestionInput(item),
                  let answers = next.questionDrafts[requestId]?.answers(for: item.questions) else {
                return ReduceResult(state: next)
            }
            return Self.sendQuestionResponse(.answer(answers), requestId: requestId, in: next)

        case .dismissQuestion(let requestId):
            guard let item = next.userQuestions.first(where: { $0.requestId == requestId }),
                  item.mcpServer != nil,
                  next.acceptsQuestionInput(item) else {
                return ReduceResult(state: next)
            }
            return Self.sendQuestionResponse(.cancel, requestId: requestId, in: next)

        case .questionSettled(let settledSessionId, let requestId, let cancelled):
            guard next.sessionId == settledSessionId, next.questionPhases[requestId] == .sending else {
                return ReduceResult(state: next)
            }
            next.isOffline = false
            next.questionPhases[requestId] = cancelled ? .closed("답하지 않고 닫힌 질문입니다.") : .sent
            return Self.scheduleSubagentResync(in: next)

        case .questionFailed(let failedSessionId, let requestId, let code, let message, let isUncertainOutcome):
            guard next.sessionId == failedSessionId, next.questionPhases[requestId] == .sending else {
                return ReduceResult(state: next)
            }
            if isUncertainOutcome {
                next.questionPhases[requestId] = .uncertain(.idle, SessionQuestionOutcomeCopy.uncertainNotice)
                return ReduceResult(state: next)
            }
            let phase = SessionQuestionPhase.refusal(code: code, message: message)
            next.questionPhases[requestId] = phase
            return phase.acceptsInput ? ReduceResult(state: next) : Self.scheduleSubagentResync(in: next)

        case .beginQuestionOutcomeCheck(let requestId):
            guard next.userQuestions.contains(where: { $0.requestId == requestId }),
                  case .uncertain(let checkState, _)? = next.questionPhases[requestId],
                  checkState != .checking else {
                return ReduceResult(state: next)
            }
            next.questionPhases[requestId] = .uncertain(.checking, SessionQuestionOutcomeCopy.checkingNotice)
            return ReduceResult(state: next)

        case .questionOutcomeChecked(let checkedSessionId, let requestId, let result):
            guard next.sessionId == checkedSessionId,
                  case .uncertain? = next.questionPhases[requestId] else {
                return ReduceResult(state: next)
            }
            switch result {
            case .settled(let status):
                switch status {
                case .answered:
                    next.questionPhases[requestId] = .sent
                case .cancelled:
                    next.questionPhases[requestId] = .closed("답하지 않고 닫힌 질문입니다.")
                case .declined:
                    next.questionPhases[requestId] = .closed("거절로 처리되었습니다.")
                case .failed:
                    next.questionPhases[requestId] = .closed("질문을 처리하지 못했습니다.")
                case .pending:
                    next.questionPhases[requestId] = .failed(SessionQuestionOutcomeCopy.stillOpenNotice)
                    return ReduceResult(state: next)
                }
                return Self.scheduleSubagentResync(in: next)
            case .stillOpen:
                next.questionPhases[requestId] = .failed(SessionQuestionOutcomeCopy.stillOpenNotice)
                return ReduceResult(state: next)
            case .missing:
                next.questionPhases[requestId] = .uncertain(.error, SessionQuestionOutcomeCopy.missingQuestionNotice)
                return ReduceResult(state: next)
            case .error(let message):
                next.questionPhases[requestId] = .uncertain(.error, message)
                return ReduceResult(state: next)
            }

        default:
            return ReduceResult(state: next)
        }
    }

    private static func editableQuestion(
        in state: ProjectSessionState,
        requestId: String,
        questionId: String
    ) -> SessionQuestion? {
        guard let item = state.userQuestions.first(where: { $0.requestId == requestId }),
              state.acceptsQuestionInput(item) else {
            return nil
        }
        return item.questions.first { $0.id == questionId }
    }

    private static func sendQuestionResponse(
        _ response: SessionQuestionResponse,
        requestId: String,
        in state: ProjectSessionState
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        var next = state
        next.questionPhases[requestId] = .sending
        return ReduceResult(
            state: next,
            effects: [.postQuestionResponse(sessionId: next.sessionId, requestId: requestId, response: response)]
        )
    }
}
