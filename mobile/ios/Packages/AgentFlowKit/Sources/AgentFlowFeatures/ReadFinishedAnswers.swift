import AgentFlowData
import AgentFlowDomain
import Combine
import SwiftUI

private struct ReadAloudReaderKey: EnvironmentKey {
    static let defaultValue: SpeechReader? = nil
}

private struct ReadAloudDefaultsKey: EnvironmentKey {
    static var defaultValue: UserDefaults { .standard }
}

extension EnvironmentValues {
    var readAloudReader: SpeechReader? {
        get { self[ReadAloudReaderKey.self] }
        set { self[ReadAloudReaderKey.self] = newValue }
    }

    var readAloudDefaults: UserDefaults {
        get { self[ReadAloudDefaultsKey.self] }
        set { self[ReadAloudDefaultsKey.self] = newValue }
    }
}

struct ReadAloudMoment: Equatable {
    let conversation: String?
    let loaded: Bool
    let sending: Bool
    let answering: Bool
    let answer: SpokenAnswer?
    let announced: String?

    static func bot(
        hostId: String?,
        botId: String,
        conversationId: String?,
        messages: [BotChatMessage],
        sending: Bool,
        terminal: BotChatMessageEvent?
    ) -> ReadAloudMoment {
        ReadAloudMoment(
            conversation: conversationId.map { "\(hostId ?? "")/\(botId)/\($0)" },
            loaded: conversationId != nil,
            sending: sending,
            answering: messages.contains {
                $0.role == .assistant && ($0.phase.isInProgress || (!$0.phase.isFinal && $0.isFinal == false))
            },
            answer: SpokenAnswer.latest(in: messages),
            announced: terminal.flatMap { $0.phase == .done ? $0.messageId : nil }
        )
    }

    static func session(
        hostId: String?,
        sessionId: String,
        state: ProjectSessionState,
        cached: ProjectSessionSummary?
    ) -> ReadAloudMoment {
        let shown = state.sessionId == sessionId
        return ReadAloudMoment(
            conversation: "\(hostId ?? "")/\(sessionId)",
            loaded: shown && !state.isLoading && state.errorMessage == nil,
            sending: shown && state.isSending,
            answering: state.isTurnInFlight || (state.session == nil && cached?.isActiveTurn == true),
            answer: SpokenAnswer.latest(in: state.messages),
            announced: nil
        )
    }
}

struct ReadFinishedAnswers: ViewModifier {
    let moment: ReadAloudMoment
    @Environment(\.readAloudReader) private var injected
    @Environment(\.readAloudDefaults) private var defaults
    @Environment(\.scenePhase) private var scenePhase
    @State private var answers = FinishedAnswers()
    @State private var visible = true

    private var reader: SpeechReader { injected ?? .shared }

    init(moment: ReadAloudMoment) {
        self.moment = moment
    }

    func body(content: Content) -> some View {
        content
            .onChange(of: moment, initial: true) { _, next in observe(next) }
            .onReceive(
                NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
                    .receive(on: DispatchQueue.main)
            ) { _ in
                if reader.isSpeaking, !DevicePreferences.readAloud(defaults) { reader.stop() }
            }
            .onAppear { visible = true }
            .onDisappear {
                visible = false
                reader.stop()
            }
    }

    private func observe(_ moment: ReadAloudMoment) {
        if answers.enter(moment.conversation) { reader.stop() }
        guard let finished = answers.next(
            loaded: moment.loaded,
            sending: moment.sending,
            answering: moment.answering,
            answer: moment.answer,
            announced: moment.announced
        ), visible, scenePhase != .background, DevicePreferences.readAloud(defaults),
              !DevicePreferences.quietHours(defaults).contains(Date())
        else { return }
        reader.speak(ReadAloudScope.saved(in: defaults).shortened(ReadAloudText.spoken(finished.markdown)))
    }
}
