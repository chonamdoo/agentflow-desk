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
    let loads: Int
    let stopped: Bool
    let resync: Int
    let answers: [SpokenAnswer]

    static func bot(
        hostId: String?,
        botId: String,
        conversationId: String?,
        messages: [BotChatMessage],
        loads: Int,
        stopped: Bool,
        resync: Int = 0
    ) -> ReadAloudMoment {
        ReadAloudMoment(
            conversation: conversationId.map { "\(hostId ?? "")/\(botId)/\($0)" },
            loaded: conversationId != nil,
            loads: loads,
            stopped: stopped,
            resync: resync,
            answers: SpokenAnswer.all(in: messages)
        )
    }

    static func session(hostId: String?, sessionId: String, state: ProjectSessionState) -> ReadAloudMoment {
        ReadAloudMoment(
            conversation: "\(hostId ?? "")/\(sessionId)",
            loaded: state.sessionId == sessionId,
            loads: state.loads,
            stopped: state.isInterrupting,
            resync: 0,
            answers: SpokenAnswer.all(in: state.messages)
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
            .onChange(of: moment, initial: true) { _, next in observe(next, phase: scenePhase) }
            .onChange(of: scenePhase) { _, phase in
                if phase == .background {
                    answers = FinishedAnswers()
                } else {
                    observe(moment, phase: phase)
                }
            }
            .onReceive(
                NotificationCenter.default.publisher(for: UserDefaults.didChangeNotification)
                    .receive(on: DispatchQueue.main)
            ) { _ in
                if reader.isSpeaking, !DevicePreferences.readAloud(defaults) { reader.stop() }
            }
            .onAppear {
                visible = true
                observe(moment, phase: scenePhase)
            }
            .onDisappear {
                visible = false
                answers = FinishedAnswers()
                reader.stop()
            }
    }

    private func observe(_ moment: ReadAloudMoment, phase: ScenePhase) {
        guard visible, phase != .background else { return }
        if answers.enter(moment.conversation) { reader.stop() }
        let finished = answers.next(
            loaded: moment.loaded,
            loads: moment.loads,
            stopped: moment.stopped,
            resync: moment.resync,
            answers: moment.answers
        )
        guard !finished.isEmpty, DevicePreferences.readAloud(defaults),
              !DevicePreferences.quietHours(defaults).contains(Date())
        else { return }
        let scope = ReadAloudScope.saved(in: defaults)
        for answer in finished {
            reader.enqueue(scope.shortened(ReadAloudText.spoken(answer.markdown)))
        }
    }
}
