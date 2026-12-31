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
            !settledRequestIds.contains(requestId) && (phase.isUncertainOutcome || phase == .sending) ? requestId : nil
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
            let resolvedPhase: SessionQuestionPhase = cancelled ? .closed("답하지 않고 닫힌 질문입니다.") : .sent
            if next.sessionId == settledSessionId {
                guard next.questionPhases[requestId] == .sending else {
                    return ReduceResult(state: next)
                }
                next.isOffline = false
                next.questionPhases[requestId] = resolvedPhase
                return Self.scheduleSubagentResync(in: next)
            }
            guard next.questionPhasesBySessionId[settledSessionId]?[requestId] == .sending else {
                return ReduceResult(state: next)
            }
            next.questionPhasesBySessionId[settledSessionId, default: [:]][requestId] = resolvedPhase
            return ReduceResult(state: next)

        case .questionFailed(let failedSessionId, let requestId, let code, let message, let isUncertainOutcome):
            let phase: SessionQuestionPhase = isUncertainOutcome
                ? .uncertain(.idle, SessionQuestionOutcomeCopy.uncertainNotice)
                : SessionQuestionPhase.refusal(code: code, message: message)
            if next.sessionId == failedSessionId {
                guard next.questionPhases[requestId] == .sending else {
                    return ReduceResult(state: next)
                }
                next.questionPhases[requestId] = phase
                if isUncertainOutcome || phase.acceptsInput {
                    return ReduceResult(state: next)
                }
                return Self.scheduleSubagentResync(in: next)
            }
            guard next.questionPhasesBySessionId[failedSessionId]?[requestId] == .sending else {
                return ReduceResult(state: next)
            }
            next.questionPhasesBySessionId[failedSessionId, default: [:]][requestId] = phase
            return ReduceResult(state: next)

        case .beginQuestionOutcomeCheck(let requestId):
            guard next.userQuestions.contains(where: { $0.requestId == requestId }),
                  case .uncertain(let checkState, _)? = next.questionPhases[requestId],
                  checkState != .checking else {
                return ReduceResult(state: next)
            }
            next.questionPhases[requestId] = .uncertain(.checking, SessionQuestionOutcomeCopy.checkingNotice)
            return ReduceResult(state: next)

        case .questionOutcomeChecked(let checkedSessionId, let requestId, let result):
            let isCurrentSession = next.sessionId == checkedSessionId
            let currentPhase = isCurrentSession
                ? next.questionPhases[requestId]
                : next.questionPhasesBySessionId[checkedSessionId]?[requestId]
            guard case .uncertain? = currentPhase else {
                return ReduceResult(state: next)
            }
            let nextPhase: SessionQuestionPhase
            var shouldResync = false
            switch result {
            case .settled(let status):
                switch status {
                case .answered:
                    nextPhase = .sent
                    shouldResync = true
                case .cancelled:
                    nextPhase = .closed("답하지 않고 닫힌 질문입니다.")
                    shouldResync = true
                case .declined:
                    nextPhase = .closed("거절로 처리되었습니다.")
                    shouldResync = true
                case .failed:
                    nextPhase = .closed("질문을 처리하지 못했습니다.")
                    shouldResync = true
                case .pending:
                    nextPhase = .failed(SessionQuestionOutcomeCopy.stillOpenNotice)
                }
            case .stillOpen:
                nextPhase = .failed(SessionQuestionOutcomeCopy.stillOpenNotice)
            case .missing:
                nextPhase = .uncertain(.error, SessionQuestionOutcomeCopy.missingQuestionNotice)
            case .error(let message):
                nextPhase = .uncertain(.error, message)
            }
            if isCurrentSession {
                next.questionPhases[requestId] = nextPhase
                return shouldResync ? Self.scheduleSubagentResync(in: next) : ReduceResult(state: next)
            }
            next.questionPhasesBySessionId[checkedSessionId, default: [:]][requestId] = nextPhase
            return ReduceResult(state: next)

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
