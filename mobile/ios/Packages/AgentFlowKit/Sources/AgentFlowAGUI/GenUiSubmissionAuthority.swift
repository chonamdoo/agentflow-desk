import AgentFlowDomain
import Foundation
import Observation

public struct GenUiThread: Sendable, Hashable {
    public let hostId: String
    public let botId: String

    public init(hostId: String, botId: String) {
        self.hostId = hostId
        self.botId = botId
    }
}

@MainActor
@Observable
public final class GenUiSubmissionAuthority {
    public struct RecoveryTicket: Sendable, Equatable {
        let thread: GenUiThread
        let epoch: Int
        let request: Int
        let change: Int
    }

    private struct ThreadState {
        var isThreadHeld = false
        var heldBlocks: Set<String> = []
        var restoredCards: [String: GenUiBlock] = [:]
        var inFlightBlocks: Set<String> = []
        var submittedBlocks: Set<String> = []
        var epoch = 0
        var request = 0
        var change = 0
        var changedBlocks: [String: Int] = [:]

        init(isThreadHeld: Bool = false) {
            self.isThreadHeld = isThreadHeld
        }

        init(_ record: GenUiHoldRecord) {
            isThreadHeld = record.isThreadHeld
            submittedBlocks = Set(record.submittedBlocks)
            heldBlocks = Set(record.heldBlocks).subtracting(submittedBlocks)
        }

        var needsServerState: Bool { isThreadHeld || !heldBlocks.isEmpty }

        func record(for thread: GenUiThread) -> GenUiHoldRecord? {
            let unsettled = heldBlocks.union(inFlightBlocks).subtracting(submittedBlocks)
            guard isThreadHeld || !unsettled.isEmpty || !submittedBlocks.isEmpty else { return nil }
            return GenUiHoldRecord(
                hostId: thread.hostId, botId: thread.botId, isThreadHeld: isThreadHeld,
                heldBlocks: unsettled.sorted(), submittedBlocks: submittedBlocks.sorted()
            )
        }

        func isHeld(_ blockId: String) -> Bool {
            heldBlocks.contains(blockId) || submittedBlocks.contains(blockId)
                || (isThreadHeld && restoredCards[blockId] == nil)
        }

        mutating func hold(_ blockIds: Set<String>) {
            heldBlocks.formUnion(blockIds)
            blockIds.forEach { restoredCards[$0] = nil }
        }

        mutating func markChanged(_ blockIds: Set<String>) {
            change += 1
            blockIds.forEach { changedBlocks[$0] = change }
        }

        func differsFromRestored(_ activity: AgUiActivityItem) -> Bool {
            guard let blockId = activity.submissionBlockId, let restored = restoredCards[blockId] else { return false }
            return GenUiActivityMapper.block(from: activity, agentName: "") != restored
        }
    }

    private var changedThreads: [GenUiThread: ThreadState]?
    @ObservationIgnored private let restoredThreads: [GenUiThread: ThreadState]
    @ObservationIgnored private let isArchiveCorrupt: Bool
    @ObservationIgnored private let archive: GenUiHoldArchive?

    public nonisolated init(archive: GenUiHoldArchive? = nil) {
        self.archive = archive
        switch archive?.loadState() ?? .empty {
        case .empty:
            restoredThreads = [:]
            isArchiveCorrupt = false
        case .loaded(let records):
            restoredThreads = Dictionary(
                records.map { (GenUiThread(hostId: $0.hostId, botId: $0.botId), ThreadState($0)) },
                uniquingKeysWith: { first, _ in first }
            )
            isArchiveCorrupt = false
        case .corrupt:
            restoredThreads = [:]
            isArchiveCorrupt = true
        }
    }

    private var threads: [GenUiThread: ThreadState] {
        get { changedThreads ?? restoredThreads }
        set {
            let saved = Self.records(of: threads)
            changedThreads = newValue
            guard !isArchiveCorrupt else { return }
            let next = Self.records(of: newValue)
            if next != saved { archive?.save(next) }
        }
    }

    private func existingState(for thread: GenUiThread) -> ThreadState? {
        threads[thread] ?? (isArchiveCorrupt ? ThreadState(isThreadHeld: true) : nil)
    }

    private static func records(of threads: [GenUiThread: ThreadState]) -> [GenUiHoldRecord] {
        threads.compactMap { $0.value.record(for: $0.key) }
            .sorted { ($0.hostId, $0.botId) < ($1.hostId, $1.botId) }
    }

    public func isHeld(_ thread: GenUiThread, blockId: String) -> Bool {
        existingState(for: thread)?.isHeld(blockId) ?? false
    }

    public func isHeld(_ activity: AgUiActivityItem, in thread: GenUiThread) -> Bool {
        guard let blockId = activity.submissionBlockId else { return false }
        let isForeign = activity.boundBotId != nil && activity.boundBotId != thread.botId
        guard !isForeign, !activity.isClosed else { return true }
        guard let state = existingState(for: thread) else { return false }
        return state.isHeld(blockId)
    }

    public func holdThread(_ thread: GenUiThread) {
        var state = existingState(for: thread) ?? ThreadState()
        state.isThreadHeld = true
        state.restoredCards = [:]
        state.epoch += 1
        threads[thread] = state
    }

    public func receive(_ event: AgUiEvent, in thread: GenUiThread, state: AgUiSessionState) -> AgUiSessionState {
        guard case .genUiActivity(let frame) = event else { return AgUiStateReducer.apply(event, to: state) }
        switch frame.owner {
        case .unreadable, .conflict:
            holdThread(thread)
            return state
        case .valid(let botId) where botId != thread.botId:
            return state
        case .valid, .missing:
            break
        }
        guard !frame.hasUnreadableBlockId,
              let messageBlockId = GenUiActivityMapper.blockId(ofMessage: frame.messageId) else {
            holdThread(thread)
            return state
        }
        let namedBlocks = frame.blockIds(in: state, messageBlockId: messageBlockId)
        guard namedBlocks.count == 1 else {
            holdThread(thread)
            return state
        }
        let next = AgUiStateReducer.apply(event, to: state)
        let blockIds = namedBlocks.union(frame.blockIds(in: next, messageBlockId: messageBlockId))
        guard blockIds.count == 1 else {
            holdThread(thread)
            return state
        }
        let named = next.activities.first(where: frame.names)
        let isClosed = frame.isRejected || named.map { $0.isRejected || $0.isClosed } ?? false
        track(blockIds, isClosed: isClosed, shown: named, in: thread)
        return next.keepingCards(rejectedSince: state)
    }

    private func track(_ blockIds: Set<String>, isClosed: Bool, shown: AgUiActivityItem?, in thread: GenUiThread) {
        var state = existingState(for: thread) ?? ThreadState()
        let mustHold = isClosed || shown.map(state.differsFromRestored) ?? false
        guard mustHold || state.needsServerState else { return }
        guard mustHold || !blockIds.allSatisfy({ state.restoredCards[$0] != nil }) else { return }
        if mustHold || !state.heldBlocks.isDisjoint(with: blockIds) { state.hold(blockIds) }
        state.markChanged(blockIds)
        threads[thread] = state
    }

    public func beginSubmission(_ thread: GenUiThread, blockId: String) -> Bool {
        var state = threads[thread] ?? ThreadState()
        guard !(isArchiveCorrupt && threads[thread] == nil),
              !state.isHeld(blockId),
              state.inFlightBlocks.insert(blockId).inserted else { return false }
        threads[thread] = state
        return true
    }

    public func finishSubmission(_ thread: GenUiThread, blockId: String, accepted: Bool) {
        guard var state = threads[thread] else { return }
        state.inFlightBlocks.remove(blockId)
        state.restoredCards[blockId] = nil
        if accepted {
            state.heldBlocks.remove(blockId)
            state.submittedBlocks.insert(blockId)
        } else {
            state.hold([blockId])
        }
        state.markChanged([blockId])
        threads[thread] = state
    }

    public func beginRecovery(_ thread: GenUiThread) -> RecoveryTicket? {
        guard var state = existingState(for: thread), state.needsServerState else { return nil }
        state.request += 1
        threads[thread] = state
        return RecoveryTicket(thread: thread, epoch: state.epoch, request: state.request, change: state.change)
    }

    public func freshCards(in list: GenUiCardList, for ticket: RecoveryTicket) -> GenUiCardList? {
        guard let state = threads[ticket.thread], state.epoch == ticket.epoch, state.request == ticket.request,
              list.botId == ticket.thread.botId else { return nil }
        return list.filter { state.changedBlocks[$0.blockId, default: 0] <= ticket.change }
    }

    public func finishRecovery(_ ticket: RecoveryTicket, with list: GenUiCardList) -> Bool {
        guard let fresh = freshCards(in: list, for: ticket), var state = threads[ticket.thread] else { return false }
        let restored = state.restoredCards
        if state.isThreadHeld { state.restoredCards = [:] }
        for card in fresh.cards {
            guard card.isOpen else {
                if restored[card.blockId] != nil { state.hold([card.blockId]) }
                continue
            }
            let isSettled = state.submittedBlocks.contains(card.blockId) || state.inFlightBlocks.contains(card.blockId)
            let wasHeld = state.isThreadHeld || state.heldBlocks.contains(card.blockId)
            guard !isSettled, wasHeld || restored[card.blockId] != nil else { continue }
            state.heldBlocks.remove(card.blockId)
            state.restoredCards[card.blockId] = card.block
        }
        threads[ticket.thread] = state
        return state.change == ticket.change
    }
}

extension GenUiActivityEvent {
    var isRejected: Bool { change == .rejectedSnapshot || change == .rejectedUpdate }

    var hasUnreadableBlockId: Bool {
        switch change {
        case .snapshot(let content, _):
            switch A2UiIdentity(content["blockId"]) {
            case .absent, .exact: return false
            case .null, .blank, .malformed: return true
            }
        case .patch(let operations):
            return operations.contains { op in
                switch op {
                case .add(let path, let value), .replace(let path, let value):
                    guard path == "/blockId" else { return false }
                    if case .exact = A2UiIdentity(value) { return false }
                    return true
                case .remove:
                    return false
                }
            }
        case .rejectedSnapshot, .rejectedUpdate:
            return false
        }
    }

    var declaredBlockIds: Set<String> {
        switch change {
        case .snapshot(let content, _):
            if case .exact(let id) = A2UiIdentity(content["blockId"]) { return [id] }
            return []
        case .patch(let operations):
            var ids: Set<String> = []
            for op in operations {
                switch op {
                case .add(let path, let value), .replace(let path, let value):
                    if path == "/blockId", case .exact(let id) = A2UiIdentity(value) { ids.insert(id) }
                case .remove:
                    break
                }
            }
            return ids
        case .rejectedSnapshot, .rejectedUpdate:
            return []
        }
    }

    func names(_ activity: AgUiActivityItem) -> Bool {
        GenUiActivityMapper.isGenUi(activity.activityType) && activity.id.utf8.elementsEqual(messageId.utf8)
    }

    func blockIds(in state: AgUiSessionState, messageBlockId: String) -> Set<String> {
        var ids = Set(state.activities.filter(names).compactMap(\.submissionBlockId))
        ids.insert(messageBlockId)
        ids.formUnion(declaredBlockIds)
        return ids
    }
}

extension AgUiSessionState {
    func keepingCards(rejectedSince previous: AgUiSessionState) -> AgUiSessionState {
        var next = self
        for index in next.activities.indices where next.activities[index].isRejected {
            let exactId = next.activities[index].exactId
            guard let shown = previous.activities.first(where: { $0.exactId == exactId }) else { continue }
            next.activities[index] = shown
        }
        return next
    }
}

extension AgUiActivityItem {
    var isClosed: Bool {
        guard case .string(let status)? = content["status"] else { return false }
        return status != "open"
    }

    var submissionBlockId: String? {
        guard GenUiActivityMapper.isGenUi(activityType) else { return nil }
        return boundBlockId ?? GenUiActivityMapper.blockId(ofMessage: id)
    }
}
