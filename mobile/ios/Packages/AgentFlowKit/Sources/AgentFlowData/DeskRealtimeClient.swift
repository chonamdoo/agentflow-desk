import AgentFlowAGUI
import AgentFlowDomain
import Foundation

/// Parses Desk `/ws` JSON frames into typed `DeskRoomEvent` and `AgUiEvent` values.
public enum DeskRealtimeFrameParser {
    private struct WsEventsFrame: Decodable {
        let type: String?
        let seq: Int64?
        let connectionId: String?
        let events: [WsEventEnvelope]?
    }

    private struct WsEventEnvelope: Decodable {
        let seq: Int64?
        let type: String
        let sessionId: String?
        let payload: JsonValue?
        let ts: EventTime?
    }

    private struct SessionSchedulesFrameDTO: Decodable {
        let type: String?
        let action: String?
        let projectId: String?
        let sessionId: String?
        let revision: String?
        let at: String?
    }

    private struct EventTime: Decodable {
        let milliseconds: Int64?

        init(from decoder: Decoder) throws {
            let value = try decoder.singleValueContainer()
            if let raw = try? value.decode(Int64.self) {
                milliseconds = raw
            } else {
                let timestamp = try value.decode(FlexibleTimestamp.self)
                milliseconds = timestamp.date.flatMap { Int64(exactly: ($0.timeIntervalSince1970 * 1000).rounded()) }
            }
        }
    }

    private struct RoomMessageEventPayload: Decodable {
        let roomId: String
        let chainId: String?
        let state: String?
        let turnSeq: Int?
        let message: RoomMessageDTO
    }

    private struct RoomUpdatedEventPayload: Decodable {
        let roomId: String
        let name: String?
        let mode: String?
        let state: String?
        let turnOwner: String?
        let turnSeq: Int?
        let hopCount: Int?
        let hops: Int?
        let maxHops: Int?
        let activeChainId: String?
        let haltReason: String?
        let haltedReason: String?
        let members: [String]?
        let workspacePath: String?
        let workspaceLabel: String?
    }

    private struct RoomCompletedEventPayload: Decodable {
        let roomId: String
        let chainId: String?
        let state: String?
        let turnSeq: Int?
        let hopCount: Int?
        let hops: Int?
    }

    private struct RoomHaltedEventPayload: Decodable {
        let roomId: String
        let state: String?
        let chainId: String?
        let reason: String?
        let haltReason: String?
    }

    public struct HelloFrame: Sendable, Equatable {
        public let seq: Int64
        public let connectionId: String?

        public init(seq: Int64, connectionId: String?) {
            self.seq = seq
            self.connectionId = connectionId
        }
    }

    public static func helloFrame(from data: Data) -> HelloFrame? {
        guard let frame = try? JSONDecoder().decode(WsEventsFrame.self, from: data),
              frame.type == "hello",
              let seq = frame.seq else {
            return nil
        }
        return HelloFrame(
            seq: seq,
            connectionId: RealtimeConnectionIdStore.sanitize(frame.connectionId)
        )
    }

    private struct WsResyncEnvelope: Decodable {
        let type: String?
        let reason: String?
        let seq: Int64?
        let headSeq: Int64?
    }

    public struct ResyncFrame: Sendable, Equatable {
        public let reason: String
        public let resumeSeq: Int64?

        public init(reason: String, resumeSeq: Int64?) {
            self.reason = reason
            self.resumeSeq = resumeSeq
        }
    }

    public static func resyncFrame(from data: Data) -> ResyncFrame? {
        guard let frame = try? JSONDecoder().decode(WsResyncEnvelope.self, from: data),
              let type = frame.type,
              type == "resync" || type == "resync_required" else {
            return nil
        }
        let reason = frame.reason?.trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedReason = (reason?.isEmpty == false) ? reason! : type
        let rawSeq = frame.headSeq ?? frame.seq
        let resumeSeq = rawSeq.flatMap { $0 >= 0 ? $0 : nil }
        return ResyncFrame(reason: resolvedReason, resumeSeq: resumeSeq)
    }

    public static func isResyncRequired(from data: Data) -> Bool {
        resyncFrame(from: data) != nil
    }

    public static func maxEventSequence(from data: Data) -> Int64? {
        let decoder = JSONDecoder()
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data),
           let events = frame.events {
            return events.compactMap(\.seq).filter { $0 >= 0 }.max()
        }
        if let single = try? decoder.decode(WsEventEnvelope.self, from: data),
           single.type != "resync",
           single.type != "resync_required",
           single.type != "hello",
           let seq = single.seq,
           seq >= 0 {
            return seq
        }
        return nil
    }

    public static func parseRoomEvents(from data: Data) -> [DeskRoomEvent] {
        let decoder = JSONDecoder()
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data),
           let events = frame.events {
            return events.compactMap { decodeRoomEvent(type: $0.type, payload: $0.payload, decoder: decoder) }
        }
        if let single = try? decoder.decode(WsEventEnvelope.self, from: data) {
            if let event = decodeRoomEvent(type: single.type, payload: single.payload, decoder: decoder) {
                return [event]
            }
        }
        return []
    }

    public static func parseAgUiEvents(from data: Data) -> [AgUiEvent] {
        let decoder = JSONDecoder()
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data),
           let events = frame.events {
            return events.compactMap { decodeAgUiEnvelope($0, decoder: decoder) }
        }
        if let single = try? decoder.decode(WsEventEnvelope.self, from: data),
           let decoded = decodeAgUiEnvelope(single, decoder: decoder) {
            return [decoded]
        }
        return []
    }

    public static func parseSessionEvents(from data: Data, sessionId: String) -> [DeskSessionEvent] {
        var cursor = SessionCursor()
        return parseSessionEvents(from: data, sessionId: sessionId, cursor: &cursor)
    }

    struct SessionCursor {
        var sequence: Int64?
        private var deliveredDurable = true
        private var activeTurn: String?
        private var label: String?
        private var steps: [Int: Int] = [:]
        private(set) var lastActivity: Int64?
        var retiredTurns: Set<String> = []

        init(sequence: Int64? = nil) {
            self.sequence = sequence
        }

        mutating func resume(from head: Int64, subscribingFrom position: Int64, previous: Int64?) {
            if head < (previous ?? head) || position > (sequence ?? -1) {
                sequence = position
                deliveredDurable = false
            }
        }

        mutating func accept(_ seq: Int64?, ephemeral: Bool) -> Bool {
            guard let seq, seq >= 0 else { return true }
            if let sequence, seq < sequence { return false }
            if seq != sequence {
                sequence = seq
                deliveredDurable = false
            }
            if ephemeral { return true }
            guard !deliveredDurable else { return false }
            deliveredDurable = true
            return true
        }

        mutating func acceptProgress(turn: String, label next: String, seq: Int64?, timestamp: Int64?) -> Bool {
            guard !retiredTurns.contains(turn),
                  !turn.isEmpty || activeTurn?.isEmpty != false,
                  accept(seq, ephemeral: true) else { return false }
            if activeTurn != turn {
                if let activeTurn, !activeTurn.isEmpty {
                    retiredTurns.insert(activeTurn)
                }
                activeTurn = turn
                steps.removeAll(keepingCapacity: true)
                label = nil
                lastActivity = nil
            }
            if let timestamp, timestamp > (lastActivity ?? .min) { lastActivity = timestamp }
            if let slash = next.firstIndex(of: "/"),
               let index = Int(next[..<slash]), let total = Int(next[next.index(after: slash)...]),
               total > 0, (0...total).contains(index) {
                if let maximum = steps[total], index <= maximum { return false }
                steps[total] = index
            } else if label == next {
                return false
            }
            label = next
            return true
        }
    }

    static func parseSessionEvents(from data: Data, sessionId: String, cursor: inout SessionCursor) -> [DeskSessionEvent] {
        let decoder = JSONDecoder()
        if let scheduleFrame = try? decoder.decode(SessionSchedulesFrameDTO.self, from: data),
           scheduleFrame.type == "session_schedules",
           let frameSessionId = scheduleFrame.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines),
           !frameSessionId.isEmpty {
            return frameSessionId == sessionId ? [.schedulesUpdated(sessionId: sessionId)] : []
        }
        let envelopes: [WsEventEnvelope]
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data),
           let events = frame.events {
            envelopes = events
        } else if let single = try? decoder.decode(WsEventEnvelope.self, from: data) {
            envelopes = [single]
        } else {
            return []
        }

        enum RawSessionSignal {
            case progress(DeskSessionEvent)
            case explicitTerminal(DeskSessionEvent)
            case deleted(DeskSessionEvent)
            case subagentUpdated(DeskSessionEvent)
            case followupsUpdated(DeskSessionEvent)
            case autonomyUpdated(DeskSessionEvent)
            case pinnedUpdated(DeskSessionEvent)
            case schedulesUpdated(DeskSessionEvent)
            case failover(DeskSessionEvent)
            case archived(DeskSessionEvent)
            case secretRequestUpdated(DeskSessionEvent)
            case sessionNonActiveTerminal
            case resyncSignal
        }

        var signals: [RawSessionSignal] = []
        var hasExplicitTerminal = false
        var hasNonActiveSessionUpdate = false

        for envelope in envelopes {
            switch envelope.type {
            case "agent.turn.progress":
                guard let payload = decodePayload(AgentTurnProgressEvent.self, from: envelope.payload, decoder: decoder),
                      payload.sessionId == sessionId else {
                    continue
                }
                let trimmedLabel = payload.label.trimmingCharacters(in: .whitespacesAndNewlines)
                let trimmedTurnId = payload.turnId.trimmingCharacters(in: .whitespacesAndNewlines)
                guard cursor.acceptProgress(turn: trimmedTurnId, label: trimmedLabel, seq: envelope.seq, timestamp: envelope.ts?.milliseconds) else { continue }
                signals.append(
                    .progress(
                        .progress(
                            sessionId: sessionId,
                            turnId: trimmedTurnId.isEmpty ? nil : trimmedTurnId,
                            label: trimmedLabel.isEmpty ? nil : trimmedLabel
                        )
                    )
                )
            case "agent.turn.started":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["turn"]?.objectValue?["sessionId"]?.stringValue
                guard eventSessionId == sessionId, cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.resyncSignal)
            case "session_schedules":
                let eventSessionId = envelope.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
                    ?? envelope.payload?.objectValue?["sessionId"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
                    ?? envelope.payload?.objectValue?["session"]?.objectValue?["id"]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines)
                guard eventSessionId == sessionId, cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.schedulesUpdated(.schedulesUpdated(sessionId: sessionId)))
            case "session.todo_plan.changed", "session.needs_input":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["session"]?.objectValue?["id"]?.stringValue
                guard eventSessionId == sessionId, cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.resyncSignal)
            case let eventType where eventType.hasPrefix("session.queue."):
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["session"]?.objectValue?["id"]?.stringValue
                guard eventSessionId == sessionId, cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.resyncSignal)
            case "agent.turn.completed", "agent.turn.failed", "agent.turn.cancelled":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["turn"]?.objectValue?["sessionId"]?.stringValue
                guard eventSessionId == sessionId, cursor.accept(envelope.seq, ephemeral: false) else { continue }
                let rawTurnId = obj["turnId"]?.stringValue
                    ?? obj["turn"]?.objectValue?["id"]?.stringValue
                let trimmedTurnId = rawTurnId?.trimmingCharacters(in: .whitespacesAndNewlines)
                if let trimmedTurnId, !trimmedTurnId.isEmpty {
                    cursor.retiredTurns.insert(trimmedTurnId)
                }
                hasExplicitTerminal = true
                signals.append(
                    .explicitTerminal(
                        .terminal(
                            sessionId: sessionId,
                            turnId: trimmedTurnId?.isEmpty == false ? trimmedTurnId : nil
                        )
                    )
                )
            case "session.updated":
                guard let sessionObj = envelope.payload?.objectValue?["session"]?.objectValue,
                      sessionObj["id"]?.stringValue == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else {
                    continue
                }
                if let autonomy = ServerMetaMapper.autonomy(
                    requested: sessionObj["autonomy"]?.stringValue,
                    effective: sessionObj["effectiveAutonomy"]?.stringValue
                ), autonomy.effective != nil {
                    signals.append(.autonomyUpdated(.autonomyUpdated(sessionId: sessionId, autonomy: autonomy)))
                }
                if sessionObj.keys.contains("pinnedAt") {
                    signals.append(.pinnedUpdated(.pinnedUpdated(sessionId: sessionId, pinnedAt: sessionObj["pinnedAt"]?.stringValue)))
                }
                if ProjectSessionSummary.isActiveTurnStatus(sessionObj["status"]?.stringValue) {
                    signals.append(.resyncSignal)
                } else {
                    hasNonActiveSessionUpdate = true
                    signals.append(.sessionNonActiveTerminal)
                }
            case "artifact.created":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["artifact"]?.objectValue?["sessionId"]?.stringValue
                    ?? obj["sessionId"]?.stringValue
                guard eventSessionId == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else {
                    continue
                }
                signals.append(.resyncSignal)
            case "session.archived":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["session"]?.objectValue?["id"]?.stringValue
                guard eventSessionId == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else {
                    continue
                }
                signals.append(.archived(.resync(sessionId: sessionId)))
            case "session.deleted":
                guard let obj = envelope.payload?.objectValue else { continue }
                let eventSessionId = obj["sessionId"]?.stringValue
                    ?? obj["session"]?.objectValue?["id"]?.stringValue
                guard eventSessionId == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else {
                    continue
                }
                signals.append(.deleted(.deleted(sessionId: sessionId)))
            case "provider.failover":
                guard let event = envelope.payload?.objectValue.map(failoverNotification),
                      event.isSessionScoped, event.targetId == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.failover(.failover(sessionId: sessionId, event: event)))
            case SecretRequestContract.updatedEvent:
                guard let update = SecretRequestUpdateDTO.update(from: envelope.payload?.objectValue),
                      update.sessionId == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else { continue }
                signals.append(.secretRequestUpdated(.secretRequestUpdated(update)))
            case "agent.item.started", "agent.item.updated":
                if CompletionCheckMapper.isChangeEvent(envelope.payload?.objectValue, sessionId: sessionId) {
                    if cursor.accept(envelope.seq, ephemeral: false) { signals.append(.resyncSignal) }
                    continue
                }
                guard let obj = envelope.payload?.objectValue,
                      obj["sessionId"]?.stringValue == sessionId,
                      let itemObj = obj["item"]?.objectValue else {
                    continue
                }
                let itemKind = (itemObj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                if itemKind == "todo_list" || itemKind == "notice" {
                    if cursor.accept(envelope.seq, ephemeral: false) { signals.append(.resyncSignal) }
                    continue
                }
                guard itemKind == "subagent",
                      cursor.accept(envelope.seq, ephemeral: false),
                      let subagent = DtoMapper.mapSessionSubagent(
                        itemObj: itemObj,
                        turnId: obj["turnId"]?.stringValue,
                        position: nil
                      ) else {
                    continue
                }
                signals.append(.subagentUpdated(.subagentUpdated(sessionId: sessionId, subagent: subagent)))
            case "agent.item.completed":
                guard let obj = envelope.payload?.objectValue,
                      obj["sessionId"]?.stringValue == sessionId,
                      cursor.accept(envelope.seq, ephemeral: false) else { continue }
                if let itemObj = obj["item"]?.objectValue {
                    let itemKind = (itemObj["kind"]?.stringValue ?? "").trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
                    if itemKind == "subagent",
                       let subagent = DtoMapper.mapSessionSubagent(
                        itemObj: itemObj,
                        turnId: obj["turnId"]?.stringValue,
                        position: nil
                       ) {
                        signals.append(.subagentUpdated(.subagentUpdated(sessionId: sessionId, subagent: subagent.strippingControl())))
                    } else if itemKind == "followups",
                              let followups = DtoMapper.mapSessionFollowups(
                                itemObj: itemObj,
                                turnId: obj["turnId"]?.stringValue
                              ) {
                        signals.append(.followupsUpdated(.followupsUpdated(sessionId: sessionId, followups: followups)))
                    }
                }
                signals.append(.resyncSignal)
            default:
                continue
            }
        }

        var output: [DeskSessionEvent] = []
        var emittedFallbackTerminal = false
        var emittedResync = false
        for signal in signals {
            switch signal {
            case .progress(let event), .explicitTerminal(let event), .deleted(let event), .subagentUpdated(let event), .followupsUpdated(let event), .autonomyUpdated(let event), .pinnedUpdated(let event), .schedulesUpdated(let event), .failover(let event), .archived(let event), .secretRequestUpdated(let event):
                output.append(event)
            case .sessionNonActiveTerminal:
                if !hasExplicitTerminal && !emittedFallbackTerminal {
                    emittedFallbackTerminal = true
                    output.append(.terminal(sessionId: sessionId, turnId: nil))
                }
            case .resyncSignal:
                if !hasExplicitTerminal && !hasNonActiveSessionUpdate && !emittedResync {
                    emittedResync = true
                    output.append(.changed(sessionId: sessionId))
                }
            }
        }
        return output
    }

    private struct WorkTasksFrameDTO: Decodable {
        let type: String?
        let action: String?
        let projectId: String?
        let sessionId: String?
        let revision: String?
        let at: String?
    }

    public static func parseWorkTasksEvents(from data: Data) -> [PmWorkTasksRealtimeEvent] {
        guard let frame = try? JSONDecoder().decode(WorkTasksFrameDTO.self, from: data),
              frame.type == PmWorkTasksContract.eventType,
              frame.action == PmWorkTasksContract.updatedAction,
              let projectId = frame.projectId?.trimmingCharacters(in: .whitespacesAndNewlines), !projectId.isEmpty,
              let sessionId = frame.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines), !sessionId.isEmpty,
              let revision = frame.revision?.trimmingCharacters(in: .whitespacesAndNewlines), !revision.isEmpty,
              let at = frame.at?.trimmingCharacters(in: .whitespacesAndNewlines), !at.isEmpty else {
            return []
        }
        return [
            PmWorkTasksRealtimeEvent(
                action: PmWorkTasksContract.updatedAction,
                projectId: projectId,
                sessionId: sessionId,
                revision: revision,
                at: at
            )
        ]
    }

    private struct SessionAgentsFrameDTO: Decodable {
        let type: String?
        let action: String?
        let projectId: String?
        let sessionId: String?
        let revision: String?
        let at: String?
    }

    public static func parseSessionAgentsEvents(from data: Data) -> [SessionAgentsRealtimeEvent] {
        guard let frame = try? JSONDecoder().decode(SessionAgentsFrameDTO.self, from: data),
              frame.type == SessionAgentsContract.eventType,
              frame.action == SessionAgentsContract.updatedAction,
              let sessionId = frame.sessionId?.trimmingCharacters(in: .whitespacesAndNewlines), !sessionId.isEmpty,
              let revision = frame.revision?.trimmingCharacters(in: .whitespacesAndNewlines), !revision.isEmpty,
              let at = frame.at?.trimmingCharacters(in: .whitespacesAndNewlines), !at.isEmpty else {
            return []
        }
        let rawProjectId = frame.projectId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let projectId = (rawProjectId?.isEmpty == false) ? rawProjectId : nil
        return [
            SessionAgentsRealtimeEvent(
                action: SessionAgentsContract.updatedAction,
                projectId: projectId,
                sessionId: sessionId,
                revision: revision,
                at: at
            )
        ]
    }

    public static func parseInboxChangedEvents(from data: Data) -> [String] {
        let decoder = JSONDecoder()
        let envelopes: [WsEventEnvelope]
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data), let events = frame.events {
            envelopes = events
        } else if let single = try? decoder.decode(WsEventEnvelope.self, from: data) {
            envelopes = [single]
        } else {
            return []
        }
        return envelopes.compactMap { envelope in
            switch envelope.type {
            case "inbox.created", "inbox.updated", "inbox.retried":
                return envelope.type
            default:
                return nil
            }
        }
    }

    public static func parseWorkspaceEvents(from data: Data) -> [DeskWorkspaceRealtimeEvent] {
        let decoder = JSONDecoder()
        let envelopes: [WsEventEnvelope]
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data), let events = frame.events {
            envelopes = events
        } else if let single = try? decoder.decode(WsEventEnvelope.self, from: data) {
            envelopes = [single]
        } else {
            return []
        }
        return envelopes.compactMap { envelope in
            let obj = envelope.payload?.objectValue
            let botId = obj?["botId"]?.stringValue
            let type = envelope.type
            if type.hasPrefix("workflow.") {
                return .workflow(botId: botId)
            }
            if type == "schedule.updated" || type.hasPrefix("bot.routine.") {
                return .schedule(botId: botId)
            }
            if type.hasPrefix("automation.") {
                return .automation(botId: botId)
            }
            if type.hasPrefix("bot.memory.") {
                return .botMemory(botId: botId)
            }
            if type.hasPrefix("bot.dashboard.") {
                return .botDashboard(botId: botId)
            }
            if type.hasPrefix("connector.") {
                return .connector
            }
            if type.hasPrefix("channel_ticket.") {
                return .channelTicket
            }
            if type.hasPrefix("personal_action.") {
                return .personalAction
            }
            switch type {
            case "session.tool_approval.requested", "session.tool_approval.resolved":
                return .toolApproval(sessionId: obj?["sessionId"]?.stringValue)
            case "session.created", "session.updated", "session.archived":
                let projectId = obj?["projectId"]?.stringValue
                    ?? obj?["session"]?.objectValue?["projectId"]?.stringValue
                let sessionId = obj?["sessionId"]?.stringValue
                    ?? obj?["session"]?.objectValue?["id"]?.stringValue
                return .sessionLifecycle(projectId: projectId, sessionId: sessionId, deleted: false)
            case "session.deleted":
                let projectId = obj?["projectId"]?.stringValue
                let sessionId = obj?["sessionId"]?.stringValue
                    ?? obj?["session"]?.objectValue?["id"]?.stringValue
                return .sessionLifecycle(projectId: projectId, sessionId: sessionId, deleted: true)
            case "project.created", "project.updated", "project.archived", "project.removed",
                 "project.github_disconnected", "projects.reordered":
                let projectId = obj?["projectId"]?.stringValue
                    ?? obj?["project"]?.objectValue?["id"]?.stringValue
                return .projectUpdated(projectId: projectId)
            case "settings.updated":
                return .settingsUpdated
            case "providers.updated":
                return .providersUpdated
            case "bots.estop.updated":
                return .estopUpdated
            default:
                return nil
            }
        }
    }

    private static func failoverNotification(from obj: [String: JsonValue]) -> ProviderFailoverNotification {
        let from = obj["from"]?.objectValue, to = obj["to"]?.objectValue
        func text(_ source: [String: JsonValue]?, _ keys: String...) -> String? {
            keys.lazy
                .compactMap { source?[$0]?.stringValue?.trimmingCharacters(in: .whitespacesAndNewlines) }
                .first { !$0.isEmpty }
        }
        return ProviderFailoverNotification(
            scope: text(obj, "scope") ?? "", reason: text(obj, "reason") ?? "",
            fromProvider: text(from, "provider") ?? "",
            fromAccountLabel: text(from, "accountLabel", "accountId"),
            toProvider: text(to, "provider"),
            toAccountLabel: text(to, "accountLabel", "accountId"),
            resetsAt: text(obj, "resetsAt"), targetId: text(obj, "targetId") ?? "",
            projectId: text(obj, "projectId"), title: text(obj, "title"), body: text(obj, "body")
        )
    }

    public static func parseAccountFailoverEvents(from data: Data) -> [DeskFailoverRealtimeEvent] {
        let decoder = JSONDecoder()
        let envelopes: [WsEventEnvelope]
        if let frame = try? decoder.decode(WsEventsFrame.self, from: data), let events = frame.events {
            envelopes = events
        } else if let single = try? decoder.decode(WsEventEnvelope.self, from: data) {
            envelopes = [single]
        } else {
            return []
        }
        return envelopes.compactMap { envelope in
            guard let obj = envelope.payload?.objectValue else { return nil }
            switch envelope.type {
            case "provider.failover":
                return .failover(failoverNotification(from: obj))
            case "provider.limit_reached":
                return .limitReached(ProviderLimitReachedNotice(
                    sessionId: obj["sessionId"]?.stringValue ?? "", projectId: obj["projectId"]?.stringValue,
                    provider: obj["provider"]?.stringValue ?? "", model: obj["model"]?.stringValue,
                    accountId: obj["accountId"]?.stringValue, accountLabel: obj["accountLabel"]?.stringValue,
                    resetsAt: obj["resetsAt"]?.stringValue, allBackupsLimited: obj["allBackupsLimited"]?.boolValue ?? false,
                    recommendedBackupAccountId: obj["recommendedBackupAccountId"]?.stringValue,
                    recommendedBackupAccountLabel: obj["recommendedBackupAccountLabel"]?.stringValue,
                    message: obj["message"]?.stringValue ?? "", lastPrompt: obj["lastPrompt"]?.stringValue
                ))
            default: return nil
            }
        }
    }

    static func parsePersonalAssistNotices(from data: Data) -> [PersonalAssistNotice] {
        guard let frame = try? JSONDecoder().decode(WsEventsFrame.self, from: data) else { return [] }
        return (frame.events ?? []).compactMap { envelope in
            switch envelope.type {
            case "personal_assist.style_changed": return .styleChanged
            case "personal_assist.access_revoked": return .accessRevoked
            case "personal_assist.capability_changed": return .capabilityChanged
            default: return nil
            }
        }
    }

    private static func decodeAgUiEnvelope(
        _ envelope: WsEventEnvelope,
        decoder: JSONDecoder
    ) -> AgUiEvent? {
        let timestamp = envelope.ts?.milliseconds ?? 0
        switch envelope.type {
        case "agent.turn.progress":
            guard let payload = decodePayload(AgentTurnProgressEvent.self, from: envelope.payload, decoder: decoder) else {
                return nil
            }
            return .agentTurnProgress(payload, timestamp: timestamp)
        case "bot.chat.progress":
            guard let payload = decodePayload(BotChatProgressEvent.self, from: envelope.payload, decoder: decoder) else {
                return nil
            }
            return .botChatProgress(payload, timestamp: timestamp)
        case "room.progress":
            guard let payload = decodePayload(RoomProgressEvent.self, from: envelope.payload, decoder: decoder) else {
                return nil
            }
            return .roomProgress(payload, timestamp: timestamp)
        case "bot.chat.message":
            guard let payload = decodePayload(BotChatMessageEvent.self, from: envelope.payload, decoder: decoder) else {
                return nil
            }
            return .botChatMessage(payload, timestamp: timestamp)
        case "agent.turn.completed", "agent.turn.failed", "agent.turn.cancelled":
            return .custom(name: envelope.type, value: envelope.payload ?? .null, timestamp: timestamp)
        default:
            return nil
        }
    }

    private static func decodeRoomEvent(
        type: String,
        payload: JsonValue?,
        decoder: JSONDecoder
    ) -> DeskRoomEvent? {
        switch type {
        case "room.message":
            guard let body = decodePayload(RoomMessageEventPayload.self, from: payload, decoder: decoder) else {
                return nil
            }
            return .roomMessage(
                roomId: body.roomId,
                chainId: body.chainId,
                state: body.state,
                turnSeq: body.turnSeq,
                message: SurfaceMapper.roomMessage(body.message, fallbackRoomId: body.roomId)
            )
        case "room.updated":
            guard let body = decodePayload(RoomUpdatedEventPayload.self, from: payload, decoder: decoder) else {
                return nil
            }
            return .roomUpdated(
                RoomSummaryPatch(
                    roomId: body.roomId,
                    name: body.name,
                    mode: body.mode,
                    state: body.state,
                    turnOwner: body.turnOwner,
                    turnSeq: body.turnSeq,
                    hopCount: body.hopCount ?? body.hops,
                    maxHops: body.maxHops,
                    activeChainId: body.activeChainId,
                    haltReason: body.haltReason ?? body.haltedReason,
                    members: body.members,
                    workspacePath: body.workspacePath,
                    workspaceLabel: body.workspaceLabel
                )
            )
        case "room.completed", "room.chain_completed":
            guard let body = decodePayload(RoomCompletedEventPayload.self, from: payload, decoder: decoder) else {
                return nil
            }
            return .roomCompleted(
                roomId: body.roomId,
                chainId: body.chainId,
                state: body.state ?? "COMPLETED",
                turnSeq: body.turnSeq,
                hopCount: body.hopCount ?? body.hops
            )
        case "room.halted", "room.halted_loop", "room.halted_budget":
            guard let body = decodePayload(RoomHaltedEventPayload.self, from: payload, decoder: decoder) else {
                return nil
            }
            let defaultState: String
            switch type {
            case "room.halted_loop": defaultState = "HALTED_LOOP"
            case "room.halted_budget": defaultState = "HALTED_BUDGET"
            default: defaultState = "HALTED"
            }
            return .roomHalted(
                roomId: body.roomId,
                state: body.state ?? defaultState,
                chainId: body.chainId,
                reason: body.haltReason ?? body.reason
            )
        case "room.progress":
            guard let body = decodePayload(RoomProgressEvent.self, from: payload, decoder: decoder) else {
                return nil
            }
            return .roomProgress(body)
        default:
            return nil
        }
    }

    private static func decodePayload<T: Decodable>(
        _ type: T.Type,
        from value: JsonValue?,
        decoder: JSONDecoder
    ) -> T? {
        guard let value, let data = try? JSONEncoder().encode(value) else {
            return nil
        }
        return try? decoder.decode(T.self, from: data)
    }
}

package enum PersonalAssistNotice: Sendable, Equatable {
    case styleChanged
    case accessRevoked
    case capabilityChanged
    case disconnected
    case reconnected
    case resync
}

public struct DeskRealtimeReconnectState: Sendable, Equatable {
    public static let defaultJitterRatio: Double = 0.2

    public private(set) var lastSeenSeq: Int64?
    public private(set) var hasConnectedBefore: Bool
    public private(set) var consecutiveFailures: Int

    public init(
        lastSeenSeq: Int64? = nil,
        hasConnectedBefore: Bool = false,
        consecutiveFailures: Int = 0
    ) {
        self.lastSeenSeq = lastSeenSeq
        self.hasConnectedBefore = hasConnectedBefore
        self.consecutiveFailures = consecutiveFailures
    }

    public mutating func handleHello(headSeq: Int64) -> (subscribeFromSeq: Int64, shouldResync: Bool) {
        let isReconnect = hasConnectedBefore
        hasConnectedBefore = true
        consecutiveFailures = 0
        if isReconnect, let previous = lastSeenSeq {
            if headSeq < previous {
                lastSeenSeq = headSeq
                return (headSeq, true)
            }
            return (previous, true)
        }
        if lastSeenSeq == nil {
            lastSeenSeq = headSeq
        }
        return (headSeq, isReconnect)
    }

    public mutating func recordFrame(maxEventSeq: Int64?) {
        consecutiveFailures = 0
        if let maxEventSeq {
            if let current = lastSeenSeq {
                if maxEventSeq > current {
                    lastSeenSeq = maxEventSeq
                }
            } else {
                lastSeenSeq = maxEventSeq
            }
        }
    }

    public mutating func recordResync(_ resync: DeskRealtimeFrameParser.ResyncFrame) -> Bool {
        consecutiveFailures = 0
        if let seq = resync.resumeSeq, seq >= 0 {
            if resync.reason == "server_restarted" {
                lastSeenSeq = seq
            } else if let current = lastSeenSeq {
                if seq > current {
                    lastSeenSeq = seq
                }
            } else {
                lastSeenSeq = seq
            }
        }
        return true
    }

    public static func applyJitter(
        to baseDelay: Double,
        jitterRatio: Double = defaultJitterRatio,
        maxDelay: Double = 15.0,
        randomUnit: () -> Double = { Double.random(in: 0.0...1.0) }
    ) -> Double {
        let clampedBase = max(0.0, baseDelay)
        guard clampedBase > 0 else { return 0.0 }
        let clampedRatio = max(0.0, min(1.0, jitterRatio))
        let unit = max(0.0, min(1.0, randomUnit()))
        let factor = 1.0 + (unit * 2.0 - 1.0) * clampedRatio
        let upper = max(0.001, maxDelay)
        return min(upper, max(0.001, clampedBase * factor))
    }

    public mutating func recordFailureDelaySeconds(
        jitterRatio: Double = 0.0,
        randomUnit: () -> Double = { Double.random(in: 0.0...1.0) }
    ) -> Double {
        consecutiveFailures += 1
        let base = min(15.0, 0.75 * pow(2.0, Double(max(0, consecutiveFailures - 1))))
        guard jitterRatio > 0 else { return base }
        return Self.applyJitter(to: base, jitterRatio: jitterRatio, maxDelay: 15.0, randomUnit: randomUnit)
    }
}

private final class DeskBackoffWaiter: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Void, Never>?
    private var woken = false

    func wait(
        delaySeconds: Double,
        sleep: @escaping @Sendable (Double) async -> Void
    ) async {
        await withCheckedContinuation { (cont: CheckedContinuation<Void, Never>) in
            let alreadyWoken = lock.withLock { () -> Bool in
                if woken {
                    return true
                }
                continuation = cont
                return false
            }
            if alreadyWoken {
                cont.resume()
                return
            }
            Task { [weak self] in
                await sleep(delaySeconds)
                self?.wake()
            }
        }
    }

    func wake() {
        let cont = lock.withLock { () -> CheckedContinuation<Void, Never>? in
            woken = true
            let current = continuation
            continuation = nil
            return current
        }
        cont?.resume()
    }
}

private final class DeskPingGate: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<Bool, Never>?
    private var resolved = false

    func attach(_ cont: CheckedContinuation<Bool, Never>) {
        let alreadyResolved = lock.withLock { () -> Bool in
            if resolved {
                return true
            }
            continuation = cont
            return false
        }
        if alreadyResolved {
            cont.resume(returning: false)
        }
    }

    func finish(_ alive: Bool) {
        let cont = lock.withLock { () -> CheckedContinuation<Bool, Never>? in
            guard !resolved else { return nil }
            resolved = true
            let current = continuation
            continuation = nil
            return current
        }
        cont?.resume(returning: alive)
    }
}

public final class DeskRealtimeHub: @unchecked Sendable {
    public static let defaultPingIdleIntervalSeconds: Double = 25.0
    public static let defaultPongTimeoutSeconds: Double = 8.0
    public static let defaultHandshakeTimeoutSeconds: Double = 15.0

    struct EndpointKey: Equatable, Sendable {
        let profileId: String
        let environmentId: String?
        let baseURL: URL
        let scope: MobileScope
        let token: String?
    }

    enum Event: Sendable {
        case hello(
            headSeq: Int64,
            connectionId: String?,
            profile: RemoteHostProfile,
            subscribeFromSeq: Int64,
            shouldResync: Bool,
            previousSeq: Int64?
        )
        case resync(DeskRealtimeFrameParser.ResyncFrame, previousSeq: Int64?)
        case data(Data, profile: RemoteHostProfile)
        case disconnected
        case finished
    }

    private final class Subscriber: @unchecked Sendable {
        let deliveryLock = NSLock()
        let onEvent: @Sendable (Event) -> Void
        let requiresStrictSubscribeSend: Bool
        let boundHost: RemoteHostProfile?
        var pendingReplay: Event?

        init(
            onEvent: @escaping @Sendable (Event) -> Void,
            requiresStrictSubscribeSend: Bool,
            boundHost: RemoteHostProfile?,
            pendingReplay: Event?
        ) {
            self.onEvent = onEvent
            self.requiresStrictSubscribeSend = requiresStrictSubscribeSend
            self.boundHost = boundHost
            self.pendingReplay = pendingReplay
        }

        func deliver(_ event: Event) {
            deliveryLock.withLock {
                if let replay = pendingReplay {
                    pendingReplay = nil
                    onEvent(replay)
                }
                onEvent(event)
            }
        }

        func flushPendingReplay() {
            deliveryLock.withLock {
                if let replay = pendingReplay {
                    pendingReplay = nil
                    onEvent(replay)
                }
            }
        }
    }

    private let lock = NSLock()
    private let profileStore: RemoteProfileStore
    private let webSocketFactory: @Sendable (URLRequest) -> any DeskWebSocketConnection
    private let retrySleep: @Sendable (Double) async -> Void
    private let jitterRatio: Double
    private let randomUnit: @Sendable () -> Double
    private let pingIdleIntervalSeconds: Double
    private let pongTimeoutSeconds: Double
    private let handshakeTimeoutSeconds: Double
    private let watchdogSleep: @Sendable (Double) async throws -> Void
    private let connectionIdStore: RealtimeConnectionIdStore?
    private let unauthorizedHandlerBox: UnauthorizedHandlerBox
    private var activeContinuity: RemoteContinuityLifecycle

    public var continuityLifecycle: RemoteContinuityLifecycle {
        lock.withLock { activeContinuity }
    }

    private var subscribers: [UUID: Subscriber] = [:]
    private var runTask: Task<Void, Never>?
    private var runGeneration: UInt64 = 0
    private var hubEpoch: UInt64 = 0
    private var connectionToken: UInt64 = 0
    private var activeSocket: (any DeskWebSocketConnection)?
    private var activeEndpoint: EndpointKey?
    private var lastBoundEndpoint: EndpointKey?
    private var activeBackoffWaiter: DeskBackoffWaiter?
    private var reconnectState = DeskRealtimeReconnectState()
    private var isConnected = false
    private var hasKnownDisconnect = false
    private var lastHello: (headSeq: Int64, connectionId: String?, profile: RemoteHostProfile)?
    private var skipNextBackoff = false
    private var openedSockets = 0

    init(
        profileStore: RemoteProfileStore,
        webSocketFactory: @escaping @Sendable (URLRequest) -> any DeskWebSocketConnection,
        retrySleep: @escaping @Sendable (Double) async -> Void,
        jitterRatio: Double = DeskRealtimeReconnectState.defaultJitterRatio,
        randomUnit: @escaping @Sendable () -> Double = { Double.random(in: 0.0...1.0) },
        pingIdleIntervalSeconds: Double = DeskRealtimeHub.defaultPingIdleIntervalSeconds,
        pongTimeoutSeconds: Double = DeskRealtimeHub.defaultPongTimeoutSeconds,
        handshakeTimeoutSeconds: Double = DeskRealtimeHub.defaultHandshakeTimeoutSeconds,
        watchdogSleep: @escaping @Sendable (Double) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        },
        connectionIdStore: RealtimeConnectionIdStore?,
        unauthorizedHandlerBox: UnauthorizedHandlerBox,
        continuityLifecycle: RemoteContinuityLifecycle = RemoteContinuityLifecycle()
    ) {
        self.profileStore = profileStore
        self.webSocketFactory = webSocketFactory
        self.retrySleep = retrySleep
        self.jitterRatio = jitterRatio
        self.randomUnit = randomUnit
        self.pingIdleIntervalSeconds = pingIdleIntervalSeconds
        self.pongTimeoutSeconds = pongTimeoutSeconds
        self.handshakeTimeoutSeconds = handshakeTimeoutSeconds
        self.watchdogSleep = watchdogSleep
        self.connectionIdStore = connectionIdStore
        self.unauthorizedHandlerBox = unauthorizedHandlerBox
        self.activeContinuity = continuityLifecycle
    }

    public var subscriberCount: Int {
        lock.withLock { subscribers.count }
    }

    public var openedSocketCount: Int {
        lock.withLock { openedSockets }
    }

    public var isSocketOpen: Bool {
        lock.withLock { isConnected }
    }

    public var isEncryptedRemoteExposed: Bool {
        continuityLifecycle.isEncryptedRemoteExposed
    }

    public func notifyNetworkChanged(_ kind: RemoteNetworkLifecycleKind) -> RemoteNetworkChangeLifecycleOutcome {
        continuityLifecycle.onNetworkChanged(kind)
    }

    public func notifyBackgroundReturn() -> RemoteBackgroundReturnOutcome {
        let outcome = continuityLifecycle.onBackgroundReturn()
        if outcome.shouldRecoverReads {
            probeOrReconnect()
        }
        return outcome
    }

    func subscribe(
        requiresStrictSubscribeSend: Bool,
        boundHost: RemoteHostProfile? = nil,
        onEvent: @escaping @Sendable (Event) -> Void
    ) -> UUID {
        let id = UUID()
        let entry: Subscriber = lock.withLock {
            let replay: Event?
            if isConnected, let lastHello {
                replay = .hello(
                    headSeq: lastHello.headSeq,
                    connectionId: lastHello.connectionId,
                    profile: lastHello.profile,
                    subscribeFromSeq: lastHello.headSeq,
                    shouldResync: false,
                    previousSeq: reconnectState.lastSeenSeq
                )
            } else if hasKnownDisconnect {
                replay = .disconnected
            } else {
                replay = nil
            }
            let subscriber = Subscriber(
                onEvent: onEvent,
                requiresStrictSubscribeSend: requiresStrictSubscribeSend,
                boundHost: boundHost,
                pendingReplay: replay
            )
            subscribers[id] = subscriber
            if runTask == nil {
                runGeneration &+= 1
                let generationToStart = runGeneration
                runTask = Task<Void, Never> { [weak self] in
                    guard let self else { return }
                    await self.runLoop(generation: generationToStart)
                }
            }
            return subscriber
        }
        entry.flushPendingReplay()
        return id
    }

    func unsubscribe(_ id: UUID) {
        let (socketToClose, taskToCancel, waiterToWake): ((any DeskWebSocketConnection)?, Task<Void, Never>?, DeskBackoffWaiter?) = lock.withLock {
            subscribers.removeValue(forKey: id)
            guard subscribers.isEmpty else {
                return (nil, nil, nil)
            }
            runGeneration &+= 1
            hubEpoch &+= 1
            connectionToken &+= 1
            let task = runTask
            runTask = nil
            let socket = activeSocket
            activeSocket = nil
            activeEndpoint = nil
            let waiter = activeBackoffWaiter
            activeBackoffWaiter = nil
            isConnected = false
            hasKnownDisconnect = false
            lastHello = nil
            skipNextBackoff = false
            reconnectState = DeskRealtimeReconnectState()
            return (socket, task, waiter)
        }
        waiterToWake?.wake()
        taskToCancel?.cancel()
        socketToClose?.cancel(with: .normalClosure, reason: nil)
    }

    public func invalidate() {
        let (socketToClose, waiterToWake): ((any DeskWebSocketConnection)?, DeskBackoffWaiter?) = lock.withLock {
            hubEpoch &+= 1
            connectionToken &+= 1
            let socket = activeSocket
            activeSocket = nil
            activeEndpoint = nil
            let waiter = activeBackoffWaiter
            activeBackoffWaiter = nil
            isConnected = false
            lastHello = nil
            skipNextBackoff = true
            reconnectState = DeskRealtimeReconnectState()
            return (socket, waiter)
        }
        waiterToWake?.wake()
        socketToClose?.cancel(with: .goingAway, reason: nil)
    }

    public func probeOrReconnect() {
        let (waiterToWake, socketToProbe, socketToCancel, probeGeneration, probeToken): (
            DeskBackoffWaiter?,
            (any DeskWebSocketConnection)?,
            (any DeskWebSocketConnection)?,
            UInt64,
            UInt64
        ) = lock.withLock {
            if let waiter = activeBackoffWaiter {
                activeBackoffWaiter = nil
                skipNextBackoff = true
                return (waiter, nil, nil, runGeneration, connectionToken)
            }
            if let socket = activeSocket {
                if isConnected {
                    return (nil, socket, nil, runGeneration, connectionToken)
                }
                skipNextBackoff = true
                return (nil, nil, socket, runGeneration, connectionToken)
            }
            return (nil, nil, nil, runGeneration, connectionToken)
        }
        if let waiterToWake {
            waiterToWake.wake()
            return
        }
        if let socketToCancel {
            socketToCancel.cancel(with: .goingAway, reason: nil)
            return
        }
        guard let socketToProbe else { return }
        Task<Void, Never> { [weak self] in
            guard let self else { return }
            let alive = await self.performPing(socket: socketToProbe, timeoutSeconds: self.pongTimeoutSeconds)
            if !alive && self.isCurrentConnection(generation: probeGeneration, connectionToken: probeToken) {
                socketToProbe.cancel(with: .goingAway, reason: nil)
            }
        }
    }

    func cancelActiveSocket() {
        let socketToClose: (any DeskWebSocketConnection)? = lock.withLock {
            activeSocket
        }
        socketToClose?.cancel(with: .goingAway, reason: nil)
    }

    private func isCurrentConnection(generation: UInt64, connectionToken token: UInt64) -> Bool {
        lock.withLock {
            runGeneration == generation && connectionToken == token && !subscribers.isEmpty
        }
    }

    private func performPing(
        socket: any DeskWebSocketConnection,
        timeoutSeconds: Double
    ) async -> Bool {
        let gate = DeskPingGate()
        let timeoutSleep = self.watchdogSleep
        let timeoutTask = Task<Void, Never> {
            do {
                try await timeoutSleep(timeoutSeconds)
            } catch {
                return
            }
            gate.finish(false)
        }
        let alive = await withCheckedContinuation { (cont: CheckedContinuation<Bool, Never>) in
            gate.attach(cont)
            socket.sendPing { error in
                gate.finish(error == nil)
            }
        }
        timeoutTask.cancel()
        return alive
    }

    private func runWatchdog(
        socket: any DeskWebSocketConnection,
        generation: UInt64,
        connectionToken token: UInt64
    ) async {
        while !Task.isCancelled && isCurrentConnection(generation: generation, connectionToken: token) {
            do {
                try await watchdogSleep(pingIdleIntervalSeconds)
            } catch {
                return
            }
            guard !Task.isCancelled && isCurrentConnection(generation: generation, connectionToken: token) else {
                return
            }
            let alive = await performPing(socket: socket, timeoutSeconds: pongTimeoutSeconds)
            if !alive && isCurrentConnection(generation: generation, connectionToken: token) {
                socket.cancel(with: .goingAway, reason: nil)
                return
            }
        }
    }

    private func broadcast(_ event: Event) {
        let targets = lock.withLock { Array(subscribers.values) }
        for target in targets {
            target.deliver(event)
        }
    }

    private func hasActiveSubscribers(generation: UInt64) -> Bool {
        lock.withLock {
            runGeneration == generation && !subscribers.isEmpty
        }
    }

    private func runLoop(generation: UInt64) async {
        while !Task.isCancelled && hasActiveSubscribers(generation: generation) {
            let connectEpoch = lock.withLock { hubEpoch }
            guard let profile = await profileStore.activeProfile(),
                  let wsURL = LiveDeskRoomRealtimeClient.webSocketURL(for: profile) else {
                let stale = lock.withLock { hubEpoch != connectEpoch }
                if stale { continue }
                lock.withLock {
                    isConnected = false
                    hasKnownDisconnect = true
                    lastHello = nil
                    activeEndpoint = nil
                    if runGeneration == generation {
                        runTask = nil
                    }
                }
                broadcast(.disconnected)
                broadcast(.finished)
                return
            }
            if lock.withLock({ hubEpoch != connectEpoch }) {
                continue
            }
            let (rejectedSubscribers, shouldReturn) = lock.withLock { () -> ([Subscriber], Bool) in
                var rejected: [Subscriber] = []
                for (id, sub) in subscribers {
                    if let boundHost = sub.boundHost,
                       !LiveDeskRoomRealtimeClient.isSameDesk(boundHost, profile) {
                        rejected.append(sub)
                        subscribers.removeValue(forKey: id)
                    }
                }
                if subscribers.isEmpty {
                    isConnected = false
                    lastHello = nil
                    activeEndpoint = nil
                    if runGeneration == generation {
                        runTask = nil
                    }
                    return (rejected, true)
                }
                return (rejected, false)
            }
            for rejected in rejectedSubscribers {
                rejected.deliver(.disconnected)
                rejected.deliver(.finished)
            }
            if shouldReturn {
                return
            }
            let rawToken = await profileStore.bearerToken(for: profile.id)
            if lock.withLock({ hubEpoch != connectEpoch }) {
                continue
            }
            let endpoint = EndpointKey(
                profileId: profile.id,
                environmentId: profile.environmentId,
                baseURL: profile.baseURL,
                scope: profile.scope,
                token: rawToken
            )
            guard !Task.isCancelled && hasActiveSubscribers(generation: generation) else {
                return
            }
            let isSecure = profile.transport == .loopback || wsURL.scheme == "wss"
            var request = URLRequest(url: wsURL)
            request.timeoutInterval = .infinity
            if isSecure, let token = rawToken, !token.isEmpty {
                request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            }
            let socket = webSocketFactory(request)
            let myTokenAndContinuity: (UInt64, RemoteContinuityLifecycle)? = lock.withLock {
                guard runGeneration == generation, hubEpoch == connectEpoch, !subscribers.isEmpty else {
                    return nil
                }
                let endpointChangedFromLast = lastBoundEndpoint != nil && lastBoundEndpoint != endpoint
                if endpointChangedFromLast {
                    if activeEndpoint != endpoint {
                        reconnectState = DeskRealtimeReconnectState()
                    }
                    activeContinuity.onHostSwitched(to: endpoint.profileId)
                    activeContinuity = RemoteContinuityLifecycle(hostId: endpoint.profileId)
                } else if lastBoundEndpoint == nil && !activeContinuity.snapshot().revoked {
                    if activeContinuity.snapshot().hostId != endpoint.profileId {
                        activeContinuity.onHostSwitched(to: endpoint.profileId)
                    }
                }
                lastBoundEndpoint = endpoint
                activeEndpoint = endpoint
                activeSocket = socket
                connectionToken &+= 1
                isConnected = false
                lastHello = nil
                skipNextBackoff = false
                openedSockets += 1
                return (connectionToken, activeContinuity)
            }
            guard let (myToken, loopContinuity) = myTokenAndContinuity else {
                socket.cancel(with: .normalClosure, reason: nil)
                continue
            }
            socket.resume()
            var watchdogTask: Task<Void, Never>?
            var handshakeTask: Task<Void, Never>? = Task<Void, Never> { [weak self] in
                guard let self else { return }
                do {
                    try await self.watchdogSleep(self.handshakeTimeoutSeconds)
                } catch {
                    return
                }
                let shouldCancel = self.lock.withLock {
                    self.runGeneration == generation
                        && self.connectionToken == myToken
                        && !self.isConnected
                        && !self.subscribers.isEmpty
                }
                if shouldCancel {
                    socket.cancel(with: .goingAway, reason: nil)
                }
            }
            var shouldStopForUnauthorized = false

            do {
                while !Task.isCancelled && isCurrentConnection(generation: generation, connectionToken: myToken) {
                    let message = try await socket.receive()
                    let data: Data
                    switch message {
                    case .string(let text):
                        data = Data(text.utf8)
                    case .data(let raw):
                        data = raw
                    @unknown default:
                        continue
                    }
                    if let hello = DeskRealtimeFrameParser.helloFrame(from: data) {
                        let (previous, decision, strictSend) = lock.withLock { () -> (Int64?, (subscribeFromSeq: Int64, shouldResync: Bool), Bool) in
                            let prev = reconnectState.lastSeenSeq
                            let dec = reconnectState.handleHello(headSeq: hello.seq)
                            let strict = subscribers.values.contains { $0.requiresStrictSubscribeSend }
                            return (prev, dec, strict)
                        }
                        let subscribePayload = #"{"type":"subscribe","fromSeq":\#(decision.subscribeFromSeq)}"#
                        let subscribeSucceeded: Bool
                        if strictSend {
                            try await socket.send(.string(subscribePayload))
                            subscribeSucceeded = true
                        } else {
                            do {
                                try await socket.send(.string(subscribePayload))
                                subscribeSucceeded = true
                            } catch {
                                subscribeSucceeded = false
                            }
                        }
                        guard subscribeSucceeded else {
                            throw URLError(.networkConnectionLost)
                        }
                        let helloTargets: [Subscriber]? = lock.withLock {
                            guard runGeneration == generation,
                                  hubEpoch == connectEpoch,
                                  connectionToken == myToken,
                                  !subscribers.isEmpty else {
                                return nil
                            }
                            isConnected = true
                            hasKnownDisconnect = false
                            lastHello = (hello.seq, hello.connectionId, profile)
                            return Array(subscribers.values)
                        }
                        guard let helloTargets else {
                            socket.cancel(with: .goingAway, reason: nil)
                            break
                        }
                        loopContinuity.onRelayConnected()
                        handshakeTask?.cancel()
                        handshakeTask = nil
                        watchdogTask?.cancel()
                        watchdogTask = Task<Void, Never> { [weak self] in
                            await self?.runWatchdog(socket: socket, generation: generation, connectionToken: myToken)
                        }
                        let helloEvent: Event = .hello(
                            headSeq: hello.seq,
                            connectionId: hello.connectionId,
                            profile: profile,
                            subscribeFromSeq: decision.subscribeFromSeq,
                            shouldResync: decision.shouldResync,
                            previousSeq: previous
                        )
                        for target in helloTargets {
                            target.deliver(helloEvent)
                        }
                        continue
                    }
                    if let resync = DeskRealtimeFrameParser.resyncFrame(from: data) {
                        let previous = lock.withLock { () -> Int64? in
                            let prev = reconnectState.lastSeenSeq
                            _ = reconnectState.recordResync(resync)
                            if resync.reason == "server_restarted", let seq = resync.resumeSeq, seq >= 0, let currentHello = lastHello {
                                lastHello = (seq, currentHello.connectionId, currentHello.profile)
                            }
                            return prev
                        }
                        broadcast(.resync(resync, previousSeq: previous))
                        if resync.reason == "server_restarted", let seq = resync.resumeSeq, seq >= 0 {
                            loopContinuity.resetReadCursorOnResync(wsSeq: seq)
                        }
                        continue
                    }
                    let maxSeq = DeskRealtimeFrameParser.maxEventSequence(from: data)
                    lock.withLock {
                        reconnectState.recordFrame(maxEventSeq: maxSeq)
                    }
                    broadcast(.data(data, profile: profile))
                    if let maxSeq {
                        loopContinuity.recordReadCursor(wsSeq: maxSeq, uiApplied: true)
                    }
                }
            } catch {
                handshakeTask?.cancel()
                handshakeTask = nil
                watchdogTask?.cancel()
                watchdogTask = nil
                lock.withLock {
                    if connectionToken == myToken {
                        isConnected = false
                        hasKnownDisconnect = true
                        lastHello = nil
                        activeSocket = nil
                    }
                }
                if !Task.isCancelled,
                   hasActiveSubscribers(generation: generation),
                   LiveDeskRoomRealtimeClient.isUnauthorizedClosure(
                       closeCodeRawValue: socket.closeCodeRawValue,
                       httpStatusCode: socket.httpStatusCode
                   ) {
                    let activeId = await profileStore.activeProfile()?.id
                    let currentToken = await profileStore.bearerToken(for: profile.id)
                    if activeId == profile.id && currentToken == rawToken {
                        shouldStopForUnauthorized = true
                        loopContinuity.onPermissionRevoked()
                        connectionIdStore?.clear(for: profile.baseURL)
                        unauthorizedHandlerBox.notify(profile.id)
                    }
                }
                if !shouldStopForUnauthorized && isCurrentConnection(generation: generation, connectionToken: myToken) {
                    loopContinuity.onRelayDisconnected()
                }
                socket.cancel(with: .goingAway, reason: nil)
                if !Task.isCancelled && hasActiveSubscribers(generation: generation) {
                    broadcast(.disconnected)
                }
            }
            handshakeTask?.cancel()
            handshakeTask = nil
            watchdogTask?.cancel()
            watchdogTask = nil

            let delayAndWaiter: (delay: Double, waiter: DeskBackoffWaiter)? = lock.withLock {
                if connectionToken == myToken {
                    isConnected = false
                    lastHello = nil
                    activeSocket = nil
                }
                if shouldStopForUnauthorized || runGeneration != generation || subscribers.isEmpty {
                    if runGeneration == generation {
                        runTask = nil
                    }
                    return nil
                }
                if skipNextBackoff || hubEpoch != connectEpoch {
                    skipNextBackoff = false
                    return (0.0, DeskBackoffWaiter())
                }
                let delay = reconnectState.recordFailureDelaySeconds(
                    jitterRatio: jitterRatio,
                    randomUnit: randomUnit
                )
                let waiter = DeskBackoffWaiter()
                activeBackoffWaiter = waiter
                return (delay, waiter)
            }
            socket.cancel(with: .normalClosure, reason: nil)
            if shouldStopForUnauthorized {
                broadcast(.finished)
                return
            }
            guard !Task.isCancelled, let delayAndWaiter else {
                return
            }
            if delayAndWaiter.delay > 0 {
                await delayAndWaiter.waiter.wait(delaySeconds: delayAndWaiter.delay, sleep: retrySleep)
                lock.withLock {
                    if activeBackoffWaiter === delayAndWaiter.waiter {
                        activeBackoffWaiter = nil
                    }
                }
            }
        }
        lock.withLock {
            if runGeneration == generation {
                runTask = nil
            }
        }
    }
}

protocol DeskWebSocketConnection: Sendable {
    var closeCodeRawValue: Int { get }
    var httpStatusCode: Int? { get }
    func resume()
    func receive() async throws -> URLSessionWebSocketTask.Message
    func send(_ message: URLSessionWebSocketTask.Message) async throws
    func sendPing(pongReceiveHandler: @escaping @Sendable (Error?) -> Void)
    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?)
}

extension DeskWebSocketConnection {
    var closeCodeRawValue: Int { URLSessionWebSocketTask.CloseCode.invalid.rawValue }
    var httpStatusCode: Int? { nil }
    func sendPing(pongReceiveHandler: @escaping @Sendable (Error?) -> Void) {
        pongReceiveHandler(nil)
    }
}

private final class URLSessionDeskWebSocketConnection: DeskWebSocketConnection, @unchecked Sendable {
    private let task: URLSessionWebSocketTask

    init(_ task: URLSessionWebSocketTask) {
        self.task = task
    }

    var closeCodeRawValue: Int {
        task.closeCode.rawValue
    }

    var httpStatusCode: Int? {
        (task.response as? HTTPURLResponse)?.statusCode
    }

    func resume() {
        task.resume()
    }

    func receive() async throws -> URLSessionWebSocketTask.Message {
        try await task.receive()
    }

    func send(_ message: URLSessionWebSocketTask.Message) async throws {
        try await task.send(message)
    }

    func sendPing(pongReceiveHandler: @escaping @Sendable (Error?) -> Void) {
        task.sendPing(pongReceiveHandler: pongReceiveHandler)
    }

    func cancel(with closeCode: URLSessionWebSocketTask.CloseCode, reason: Data?) {
        task.cancel(with: closeCode, reason: reason)
    }
}

private final class DeskRealtimeSubscriptionState: @unchecked Sendable {
    let lock = NSLock()
    var cursor = DeskRealtimeFrameParser.SessionCursor()
    var needsReconnectResync = false
    var lastConnectionId: String?
    var hasSeenHello = false
    var subscriptionId: UUID?
    var terminated = false
}

final class UnauthorizedHandlerBox: @unchecked Sendable {
    private let lock = NSLock()
    private var handler: (@Sendable (String) -> Void)?

    init(_ handler: (@Sendable (String) -> Void)? = nil) {
        self.handler = handler
    }

    func set(_ handler: (@Sendable (String) -> Void)?) {
        lock.withLock {
            self.handler = handler
        }
    }

    func notify(_ profileId: String) {
        let current = lock.withLock { handler }
        current?(profileId)
    }
}

/// Connects to Desk `/ws` and yields live `DeskRoomEvent` and progress `AgUiEvent` updates.
public final class LiveDeskRoomRealtimeClient: RoomRealtimeClient, DeskProgressStreamingClient, Sendable {
    public static let unauthorizedCloseCode = 4001

    private let profileStore: RemoteProfileStore
    private let connectionIdStore: RealtimeConnectionIdStore?
    private let unauthorizedHandlerBox: UnauthorizedHandlerBox
    public let hub: DeskRealtimeHub

    public var continuityLifecycle: RemoteContinuityLifecycle {
        hub.continuityLifecycle
    }

    public init(
        profileStore: RemoteProfileStore,
        session: URLSession = URLSessionAgUiStreamClient.makeStreamSession(),
        connectionIdStore: RealtimeConnectionIdStore? = nil,
        onUnauthorized: (@Sendable (String) -> Void)? = nil,
        continuityLifecycle: RemoteContinuityLifecycle = RemoteContinuityLifecycle()
    ) {
        let handlerBox = UnauthorizedHandlerBox(onUnauthorized)
        self.profileStore = profileStore
        self.connectionIdStore = connectionIdStore
        self.unauthorizedHandlerBox = handlerBox
        self.hub = DeskRealtimeHub(
            profileStore: profileStore,
            webSocketFactory: { request in
                URLSessionDeskWebSocketConnection(session.webSocketTask(with: request))
            },
            retrySleep: { delaySeconds in
                try? await Task.sleep(nanoseconds: UInt64(max(0, delaySeconds) * 1_000_000_000))
            },
            connectionIdStore: connectionIdStore,
            unauthorizedHandlerBox: handlerBox,
            continuityLifecycle: continuityLifecycle
        )
    }

    init(
        profileStore: RemoteProfileStore,
        webSocketFactory: @escaping @Sendable (URLRequest) -> any DeskWebSocketConnection,
        retrySleep: @escaping @Sendable (Double) async -> Void = { _ in },
        jitterRatio: Double = DeskRealtimeReconnectState.defaultJitterRatio,
        randomUnit: @escaping @Sendable () -> Double = { Double.random(in: 0.0...1.0) },
        pingIdleIntervalSeconds: Double = DeskRealtimeHub.defaultPingIdleIntervalSeconds,
        pongTimeoutSeconds: Double = DeskRealtimeHub.defaultPongTimeoutSeconds,
        handshakeTimeoutSeconds: Double = DeskRealtimeHub.defaultHandshakeTimeoutSeconds,
        watchdogSleep: @escaping @Sendable (Double) async throws -> Void = { seconds in
            try await Task.sleep(for: .seconds(seconds))
        },
        connectionIdStore: RealtimeConnectionIdStore? = nil,
        onUnauthorized: (@Sendable (String) -> Void)? = nil,
        continuityLifecycle: RemoteContinuityLifecycle = RemoteContinuityLifecycle()
    ) {
        let handlerBox = UnauthorizedHandlerBox(onUnauthorized)
        self.profileStore = profileStore
        self.connectionIdStore = connectionIdStore
        self.unauthorizedHandlerBox = handlerBox
        self.hub = DeskRealtimeHub(
            profileStore: profileStore,
            webSocketFactory: webSocketFactory,
            retrySleep: retrySleep,
            jitterRatio: jitterRatio,
            randomUnit: randomUnit,
            pingIdleIntervalSeconds: pingIdleIntervalSeconds,
            pongTimeoutSeconds: pongTimeoutSeconds,
            handshakeTimeoutSeconds: handshakeTimeoutSeconds,
            watchdogSleep: watchdogSleep,
            connectionIdStore: connectionIdStore,
            unauthorizedHandlerBox: handlerBox,
            continuityLifecycle: continuityLifecycle
        )
    }

    public func invalidateHub() {
        hub.invalidate()
    }

    public func probeOrReconnect() {
        hub.probeOrReconnect()
    }

    public func setUnauthorizedHandler(_ handler: (@Sendable (String) -> Void)?) {
        unauthorizedHandlerBox.set(handler)
    }

    static func isUnauthorizedClosure(
        closeCodeRawValue: Int,
        httpStatusCode: Int?
    ) -> Bool {
        closeCodeRawValue == unauthorizedCloseCode || httpStatusCode == 401
    }

    public static func webSocketURL(for profile: RemoteHostProfile) -> URL? {
        guard var components = URLComponents(url: profile.baseURL, resolvingAgainstBaseURL: true),
              let host = components.host,
              !host.isEmpty else {
            return nil
        }
        let transport = TailscaleAddressClassifier.classify(host: host)
        guard transport != .external else { return nil }
        let scheme = (components.scheme ?? "").lowercased()
        if scheme == "https" {
            components.scheme = "wss"
        } else if scheme == "http" && (transport == .loopback || transport == .lan) {
            components.scheme = "ws"
        } else {
            return nil
        }
        components.percentEncodedPath = "/ws"
        components.queryItems = nil
        return components.url
    }

    public func streamRoomEvents(roomId: String) -> AsyncStream<DeskRoomEvent> {
        streamWebSocketFrames(onResync: { .resync(roomId: roomId) }) { data, _ in
            DeskRealtimeFrameParser.parseRoomEvents(from: data).filter { $0.roomId == roomId }
        }
    }

    public func streamSessionEvents(sessionId: String) -> AsyncStream<DeskSessionEvent> {
        streamWebSocketFrames(
            onResync: {
                .resync(sessionId: sessionId)
            },
            onSameConnectionResync: { reason in
                reason == "projection_updated" ? .changed(sessionId: sessionId) : .resync(sessionId: sessionId)
            },
            onDisconnect: {
                .disconnected(sessionId: sessionId)
            },
            trackConnectionId: true
        ) { data, cursor in
            DeskRealtimeFrameParser.parseSessionEvents(from: data, sessionId: sessionId, cursor: &cursor)
        }
    }

    public func streamAccountFailoverEvents() -> AsyncStream<DeskFailoverRealtimeEvent> {
        streamWebSocketFrames { data, _ in
            DeskRealtimeFrameParser.parseAccountFailoverEvents(from: data)
        }
    }

    public func streamInboxEvents() -> AsyncStream<Void> {
        streamWebSocketFrames(onResync: { () }) { data, _ in
            DeskRealtimeFrameParser.parseInboxChangedEvents(from: data).map { _ in () }
        }
    }

    public func streamWorkspaceEvents() -> AsyncStream<DeskWorkspaceRealtimeEvent> {
        streamWebSocketFrames(
            onResync: { .resync },
            emitResyncOnInitialHello: true
        ) { data, _ in
            DeskRealtimeFrameParser.parseWorkspaceEvents(from: data)
        }
    }

    public func streamHostResourcesEvents() -> AsyncStream<HostResourcesRealtimeEvent> {
        streamWebSocketFrames(
            onResync: { .reconnected },
            onDisconnect: { .disconnected },
            emitResyncOnInitialHello: true
        ) { data, _ in
            HostResourcesRealtimeParser.parseEvents(from: data)
        }
    }

    public func streamWorkTasksEvents(sessionId: String? = nil) -> AsyncStream<PmWorkTasksStreamEvent> {
        let targetSessionId = sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let filterId = (targetSessionId?.isEmpty == false) ? targetSessionId : nil
        return streamWebSocketFrames(
            onResync: { .resync },
            onDisconnect: { .disconnected },
            emitResyncOnInitialHello: true
        ) { data, _ in
            DeskRealtimeFrameParser.parseWorkTasksEvents(from: data)
                .filter { filterId == nil || $0.matches(sessionId: filterId!) }
                .map { .updated($0) }
        }
    }

    public func streamSessionAgentsEvents(sessionId: String? = nil) -> AsyncStream<SessionAgentsStreamEvent> {
        let targetSessionId = sessionId?.trimmingCharacters(in: .whitespacesAndNewlines)
        let filterId = (targetSessionId?.isEmpty == false) ? targetSessionId : nil
        return streamWebSocketFrames(
            onResync: { .resync },
            onDisconnect: { .disconnected },
            emitResyncOnInitialHello: true
        ) { data, _ in
            DeskRealtimeFrameParser.parseSessionAgentsEvents(from: data)
                .filter { filterId == nil || $0.matches(sessionId: filterId!) }
                .map { .updated($0) }
        }
    }

    package func streamPersonalAssistNotices() -> AsyncStream<PersonalAssistNotice> {
        streamWebSocketFrames(
            onResync: { .reconnected },
            onSameConnectionResync: { _ in .resync },
            onDisconnect: { .disconnected },
            emitResyncOnInitialHello: true
        ) { data, _ in
            DeskRealtimeFrameParser.parsePersonalAssistNotices(from: data)
        }
    }

    public func streamProgressEvents(botId: String, runId: String?) -> AsyncStream<AgUiEvent> {
        streamWebSocketFrames(
            onResync: {
                .custom(
                    name: "desk.realtime.resync",
                    value: .object(["botId": .string(botId)]),
                    timestamp: 0
                )
            }
        ) { data, _ in
            DeskRealtimeFrameParser.parseAgUiEvents(from: data).filter { event in
                Self.matchesBotScope(event: event, botId: botId, runId: runId)
            }
        }
    }

    public static func matchesBotScope(
        event: AgUiEvent,
        botId: String,
        runId: String?,
        activeConversationId: String? = nil
    ) -> Bool {
        switch event {
        case .botChatProgress(let progress, _):
            guard BotMessageMergePolicy.matchesConversation(
                eventConversationId: progress.conversationId,
                activeConversationId: activeConversationId
            ) else {
                return false
            }
            return progress.botId == botId
        case .botChatMessage(let message, _):
            guard BotMessageMergePolicy.matchesConversation(
                eventConversationId: message.conversationId,
                activeConversationId: activeConversationId
            ) else {
                return false
            }
            return message.botId == botId
        case .custom(let name, let value, _) where name == "bot.chat.message":
            guard let obj = value.objectValue,
                  let eventBotId = BotMessageMergePolicy.normalizedId(obj["botId"]?.stringValue),
                  BotMessageMergePolicy.matchesConversation(
                    eventConversationId: obj["conversationId"]?.stringValue,
                    activeConversationId: activeConversationId
                  ) else {
                return false
            }
            return eventBotId == botId
        case .agentTurnProgress:
            return true
        case .custom(let name, _, _)
            where name == "agent.turn.completed" || name == "agent.turn.failed" || name == "agent.turn.cancelled":
            return true
        case .roomProgress:
            return false
        default:
            return true
        }
    }

    static func isSameDesk(_ bound: RemoteHostProfile, _ active: RemoteHostProfile) -> Bool {
        bound.id == active.id && bound.baseURL == active.baseURL && bound.environmentId == active.environmentId
    }

    func streamWebSocketFrames<Element: Sendable>(
        onResync: (@Sendable () -> Element)? = nil,
        onSameConnectionResync: (@Sendable (String) -> Element)? = nil,
        onDisconnect: (@Sendable () -> Element)? = nil,
        emitResyncOnInitialHello: Bool = false,
        trackConnectionId: Bool = false,
        boundHost: RemoteHostProfile? = nil,
        decode: @escaping @Sendable (Data, inout DeskRealtimeFrameParser.SessionCursor) -> [Element]
    ) -> AsyncStream<Element> {
        let hub = self.hub
        let connectionIdStore = trackConnectionId ? self.connectionIdStore : nil
        let streamOwner = UUID()
        let state = DeskRealtimeSubscriptionState()
        return AsyncStream { continuation in
            let subscriptionId = hub.subscribe(
                requiresStrictSubscribeSend: emitResyncOnInitialHello,
                boundHost: boundHost
            ) { event in
                switch event {
                case .hello(let headSeq, let connectionId, let profile, let subscribeFromSeq, let hubShouldResync, let previousSeq):
                    if let boundHost, !Self.isSameDesk(boundHost, profile) {
                        connectionIdStore?.clear(owner: streamOwner)
                        let shouldEmitDisconnect = state.lock.withLock { () -> Bool in
                            guard !state.terminated else { return false }
                            state.terminated = true
                            state.lastConnectionId = nil
                            guard !state.needsReconnectResync else { return false }
                            state.needsReconnectResync = true
                            return true
                        }
                        if shouldEmitDisconnect, let disconnectItem = onDisconnect?() {
                            continuation.yield(disconnectItem)
                        }
                        continuation.finish()
                        return
                    }
                    let nextConnectionId: String?
                    if trackConnectionId && profile.scope == .standard {
                        if let connectionIdStore {
                            nextConnectionId = connectionIdStore.set(
                                connectionId,
                                baseURL: profile.baseURL,
                                owner: streamOwner,
                                onInvalidate: {
                                    hub.cancelActiveSocket()
                                }
                            )
                        } else {
                            nextConnectionId = connectionId
                        }
                    } else {
                        connectionIdStore?.clear(owner: streamOwner)
                        nextConnectionId = nil
                    }
                    let shouldResync = state.lock.withLock { () -> Bool in
                        guard !state.terminated else { return false }
                        let receivedNewConnectionId = nextConnectionId != nil && nextConnectionId != state.lastConnectionId
                        state.lastConnectionId = nextConnectionId
                        let isReconnect = state.hasSeenHello || hubShouldResync
                        state.hasSeenHello = true
                        let emit = emitResyncOnInitialHello
                            || isReconnect
                            || state.needsReconnectResync
                            || receivedNewConnectionId
                        state.cursor.resume(from: headSeq, subscribingFrom: subscribeFromSeq, previous: previousSeq)
                        state.needsReconnectResync = false
                        return emit
                    }
                    if shouldResync, let resyncItem = onResync?() {
                        continuation.yield(resyncItem)
                    }
                case .resync(let resync, let previousSeq):
                    let resyncItem: Element? = state.lock.withLock {
                        guard !state.terminated else { return nil }
                        if resync.reason == "server_restarted", let seq = resync.resumeSeq, seq >= 0 {
                            state.cursor.resume(from: seq, subscribingFrom: seq, previous: previousSeq)
                        }
                        return resync.reason == "server_restarted"
                            ? onResync?()
                            : (onSameConnectionResync?(resync.reason) ?? onResync?())
                    }
                    if let resyncItem {
                        continuation.yield(resyncItem)
                    }
                case .data(let data, let profile):
                    if let boundHost, !Self.isSameDesk(boundHost, profile) {
                        return
                    }
                    let items: [Element] = state.lock.withLock {
                        guard !state.terminated else { return [] }
                        return decode(data, &state.cursor)
                    }
                    for item in items {
                        continuation.yield(item)
                    }
                case .disconnected:
                    connectionIdStore?.clear(owner: streamOwner)
                    let shouldEmitDisconnect = state.lock.withLock { () -> Bool in
                        guard !state.terminated else { return false }
                        state.lastConnectionId = nil
                        guard !state.needsReconnectResync else { return false }
                        state.needsReconnectResync = true
                        return true
                    }
                    if shouldEmitDisconnect, let disconnectItem = onDisconnect?() {
                        continuation.yield(disconnectItem)
                    }
                case .finished:
                    connectionIdStore?.clear(owner: streamOwner)
                    let shouldFinish = state.lock.withLock { () -> Bool in
                        guard !state.terminated else { return false }
                        state.terminated = true
                        state.lastConnectionId = nil
                        return true
                    }
                    if shouldFinish {
                        continuation.finish()
                    }
                }
            }
            let alreadyTerminated = state.lock.withLock { () -> Bool in
                if state.terminated {
                    return true
                }
                state.subscriptionId = subscriptionId
                return false
            }
            if alreadyTerminated {
                hub.unsubscribe(subscriptionId)
            }
            continuation.onTermination = { _ in
                connectionIdStore?.clear(owner: streamOwner)
                let idToRemove = state.lock.withLock { () -> UUID? in
                    state.terminated = true
                    let id = state.subscriptionId
                    state.subscriptionId = nil
                    return id
                }
                if let idToRemove {
                    hub.unsubscribe(idToRemove)
                }
            }
        }
    }
}
