import Foundation

public struct MovedSession: Sendable, Equatable {
    public let from: String
    public let to: String
    public let sendToken: Int
}

extension ProjectSessionIntent {
    public static func delivered(
        sessionId: String,
        sentText: String,
        sendToken: Int,
        movedTo destination: String?
    ) -> ProjectSessionIntent {
        guard let destination else {
            return .messageSent(sessionId: sessionId, sentText: sentText, sendToken: sendToken)
        }
        return .messageMoved(sessionId: sessionId, destination: destination, sentText: sentText, sendToken: sendToken)
    }
}

extension ProjectSessionReducer {
    func moved(
        state: ProjectSessionState,
        sessionId: String,
        destination: String,
        sentText: String,
        sendToken: Int
    ) -> ReduceResult<ProjectSessionState, ProjectSessionEffect> {
        let stayed = state.sessionId == sessionId && state.activeSendToken == sendToken
        let sent = reduce(
            state: state,
            intent: .messageSent(sessionId: sessionId, sentText: sentText, sendToken: sendToken)
        )
        var next = sent.state
        if sendToken <= state.nextSendToken {
            next.movedToBySessionId[sessionId] = destination
        }
        guard !sent.effects.isEmpty else { return ReduceResult(state: next) }
        next.isAwaitingReply = false
        next.awaitingReplyBaselineCount = nil
        next.turnStartedAt = nil
        if stayed {
            next.movedSession = MovedSession(from: sessionId, to: destination, sendToken: sendToken)
        }
        return ReduceResult(state: next, effects: sent.effects)
    }
}
