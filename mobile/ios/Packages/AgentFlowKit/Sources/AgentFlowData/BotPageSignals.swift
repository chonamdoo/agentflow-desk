import AgentFlowAGUI
import AgentFlowDomain
import Foundation

package enum BotPageSignal: Sendable, Equatable {
    case changed(botId: String, pageId: String, revoked: Bool)
    case reconnected
}

package protocol BotPageSignalSource: Sendable {
    func pageSignals() -> AsyncStream<BotPageSignal>
}

extension DeskRealtimeFrameParser {
    static func parseBotPageSignals(from data: Data) -> [BotPageSignal] {
        struct Frame: Decodable {
            struct Envelope: Decodable {
                let type: String
                let payload: JsonValue?
            }

            let events: [Envelope]?
        }
        guard let frame = try? JSONDecoder().decode(Frame.self, from: data) else { return [] }
        return (frame.events ?? []).compactMap { envelope in
            guard envelope.type == "bot.page_updated",
                  let botId = envelope.payload?.objectValue?["botId"]?.stringValue,
                  let pageId = envelope.payload?.objectValue?["pageId"]?.stringValue else { return nil }
            let action = envelope.payload?.objectValue?["action"]?.stringValue
            return .changed(botId: botId, pageId: pageId, revoked: action == "revoked" || action == "deleted")
        }
    }
}

extension LiveDeskRoomRealtimeClient {
    func streamBotPageSignals(boundHost: RemoteHostProfile?) -> AsyncStream<BotPageSignal> {
        streamWebSocketFrames(
            onResync: { .reconnected }, emitResyncOnInitialHello: true, boundHost: boundHost
        ) { data, _ in
            DeskRealtimeFrameParser.parseBotPageSignals(from: data)
        }
    }
}

extension LiveBotDashboardMemoryClient: BotPageSignalSource {
    package func pageSignals() -> AsyncStream<BotPageSignal> {
        realtime.streamBotPageSignals(boundHost: boundHost)
    }
}
