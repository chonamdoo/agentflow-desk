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
        let settledRequestIds = Set(questions.filter { $0.status != .pending }.map(\.requestId))
        let keptUncertainIds = Set(questionPhases.compactMap { requestId, phase in
            !settledRequestIds.contains(requestId) && phase.isUncertainOutcome ? requestId : nil
        })
        let keepIds = pendingRequestIds.union(keptUncertainIds)
        questionDrafts = questionDrafts.filter { keepIds.contains($0.key) }
        questionPhases = questionPhases.filter { keepIds.contains($0.key) }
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

        case .beginChoiceOutcomeCheck(let targetSessionId, let messageId, let blockId):
            let key = SessionChoiceOutcome.storageKey(messageId: messageId, blockId: blockId)
            guard let existing = next.choiceOutcomesBySessionId[targetSessionId]?[key],
                  existing.isUncertain,
                  existing.checkState != .checking else {
                return ReduceResult(state: next)
            }
            next.choiceOutcomesBySessionId[targetSessionId, default: [:]][key] = SessionChoiceOutcome(
                messageId: existing.messageId,
                blockId: existing.blockId,
                submittedText: existing.submittedText,
                clientMessageId: existing.clientMessageId,
                isUncertain: true,
                checkState: .checking,
                message: SessionQuestionOutcomeCopy.checkingNotice,
                isFailure: false
            )
            return ReduceResult(state: next)

        case .choiceOutcomeChecked(let targetSessionId, let messageId, let blockId, let result):
            let key = SessionChoiceOutcome.storageKey(messageId: messageId, blockId: blockId)
            guard let existing = next.choiceOutcomesBySessionId[targetSessionId]?[key],
                  existing.isUncertain else {
                return ReduceResult(state: next)
            }
            switch result {
            case .settled:
                next.submittedChoiceMessageIdsBySessionId[targetSessionId, default: []].insert(messageId)
                next.choiceOutcomesBySessionId[targetSessionId]?.removeValue(forKey: key)
                if next.choiceOutcomesBySessionId[targetSessionId]?.isEmpty == true {
                    next.choiceOutcomesBySessionId.removeValue(forKey: targetSessionId)
                }
                if next.sessionId == targetSessionId {
                    next.loadGeneration += 1
                    next.isFetching = true
                    return ReduceResult(state: next, effects: [.fetchSession(sessionId: targetSessionId, generation: next.loadGeneration)])
                }
                return ReduceResult(state: next)
            case .open:
                next.choiceOutcomesBySessionId[targetSessionId, default: [:]][key] = SessionChoiceOutcome(
                    messageId: existing.messageId,
                    blockId: existing.blockId,
                    submittedText: existing.submittedText,
                    clientMessageId: existing.clientMessageId,
                    isUncertain: false,
                    checkState: .idle,
                    message: SessionQuestionOutcomeCopy.stillOpenNotice,
                    isFailure: false
                )
                return ReduceResult(state: next)
            case .missing:
                next.choiceOutcomesBySessionId[targetSessionId, default: [:]][key] = SessionChoiceOutcome(
                    messageId: existing.messageId,
                    blockId: existing.blockId,
                    submittedText: existing.submittedText,
                    clientMessageId: existing.clientMessageId,
                    isUncertain: true,
                    checkState: .error,
                    message: SessionQuestionOutcomeCopy.missingCardNotice,
                    isFailure: true
                )
                return ReduceResult(state: next)
            case .error(let message):
                next.choiceOutcomesBySessionId[targetSessionId, default: [:]][key] = SessionChoiceOutcome(
                    messageId: existing.messageId,
                    blockId: existing.blockId,
                    submittedText: existing.submittedText,
                    clientMessageId: existing.clientMessageId,
                    isUncertain: true,
                    checkState: .error,
                    message: message,
                    isFailure: true
                )
                return ReduceResult(state: next)
            }

        case .resetCheckingQuestionOutcomes(let targetSessionId):
            if next.sessionId == targetSessionId {
                for (requestId, phase) in next.questionPhases where phase.isCheckingOutcome {
                    next.questionPhases[requestId] = .uncertain(.error, SessionQuestionOutcomeCopy.checkFailedNotice)
                }
            }
            if var savedPhases = next.questionPhasesBySessionId[targetSessionId] {
                var changed = false
                for (requestId, phase) in savedPhases where phase.isCheckingOutcome {
                    savedPhases[requestId] = .uncertain(.error, SessionQuestionOutcomeCopy.checkFailedNotice)
                    changed = true
                }
                if changed {
                    next.questionPhasesBySessionId[targetSessionId] = savedPhases
                }
            }
            if var outcomes = next.choiceOutcomesBySessionId[targetSessionId] {
                var changed = false
                for (key, existing) in outcomes where existing.isUncertain && existing.checkState == .checking {
                    outcomes[key] = SessionChoiceOutcome(
                        messageId: existing.messageId,
                        blockId: existing.blockId,
                        submittedText: existing.submittedText,
                        clientMessageId: existing.clientMessageId,
                        isUncertain: true,
                        checkState: .error,
                        message: SessionQuestionOutcomeCopy.checkFailedNotice,
                        isFailure: true
                    )
                    changed = true
                }
                if changed {
                    next.choiceOutcomesBySessionId[targetSessionId] = outcomes
                }
            }
            return ReduceResult(state: next)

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
