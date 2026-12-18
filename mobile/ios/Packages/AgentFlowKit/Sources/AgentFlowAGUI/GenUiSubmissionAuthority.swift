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
    }

    private struct ThreadState {
        var isThreadHeld = false
        var heldBlocks: Set<String> = []
        var restoredBlocks: Set<String> = []
        var inFlightBlocks: Set<String> = []
        var submittedBlocks: Set<String> = []
        var epoch = 0
        var request = 0

        init() {}

        init(_ record: GenUiHoldRecord) {
            isThreadHeld = record.isThreadHeld
            submittedBlocks = Set(record.submittedBlocks)
            heldBlocks = submittedBlocks.union(record.heldBlocks)
        }

        var needsServerState: Bool { isThreadHeld || !heldBlocks.isEmpty || !submittedBlocks.isEmpty }

        func record(for thread: GenUiThread) -> GenUiHoldRecord? {
            let unsettled = heldBlocks.union(inFlightBlocks)
            guard isThreadHeld || !unsettled.isEmpty || !submittedBlocks.isEmpty else { return nil }
            return GenUiHoldRecord(
                hostId: thread.hostId, botId: thread.botId, isThreadHeld: isThreadHeld,
                heldBlocks: unsettled.sorted(), submittedBlocks: submittedBlocks.sorted()
            )
        }

        func isHeld(_ blockId: String) -> Bool {
            heldBlocks.contains(blockId) || (isThreadHeld && !restoredBlocks.contains(blockId))
        }

        mutating func hold(_ blockIds: Set<String>) {
            heldBlocks.formUnion(blockIds)
            restoredBlocks.subtract(blockIds)
        }
    }

    private var changedThreads: [GenUiThread: ThreadState]?
    @ObservationIgnored private let restoredThreads: [GenUiThread: ThreadState]
    @ObservationIgnored private let archive: GenUiHoldArchive?

    public nonisolated init(archive: GenUiHoldArchive? = nil) {
        self.archive = archive
        restoredThreads = Dictionary(
            (archive?.load() ?? []).map { (GenUiThread(hostId: $0.hostId, botId: $0.botId), ThreadState($0)) },
            uniquingKeysWith: { first, _ in first }
        )
    }

    private var threads: [GenUiThread: ThreadState] {
        get { changedThreads ?? restoredThreads }
        set {
            let saved = Self.records(of: threads)
            changedThreads = newValue
            let next = Self.records(of: newValue)
            if next != saved { archive?.save(next) }
        }
    }

    private static func records(of threads: [GenUiThread: ThreadState]) -> [GenUiHoldRecord] {
        threads.compactMap { $0.value.record(for: $0.key) }
            .sorted { ($0.hostId, $0.botId) < ($1.hostId, $1.botId) }
    }

    public func isHeld(_ thread: GenUiThread, blockId: String) -> Bool {
        threads[thread]?.isHeld(blockId) ?? false
    }

    public func isHeld(_ activity: AgUiActivityItem, in thread: GenUiThread) -> Bool {
        guard let blockId = activity.submissionBlockId else { return false }
        let isForeign = activity.boundBotId != nil && activity.boundBotId != thread.botId
        guard !isForeign, !activity.isClosed else { return true }
        guard let state = threads[thread] else { return false }
        return state.isHeld(blockId) || state.submittedBlocks.contains(blockId)
    }

    public func holdThread(_ thread: GenUiThread) {
        var state = threads[thread] ?? ThreadState()
        state.isThreadHeld = true
        state.restoredBlocks = []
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
            return AgUiStateReducer.apply(event, to: state)
        case .valid, .missing:
            break
        }
        let namedBlocks = frame.blockIds(in: state)
        guard !namedBlocks.isEmpty else {
            holdThread(thread)
            return state
        }
        let next = AgUiStateReducer.apply(event, to: state)
        let blockIds = namedBlocks.union(frame.blockIds(in: next))
        let isClosed = frame.isRejected || next.activities.contains { ($0.isRejected || $0.isClosed) && frame.names($0) }
        track(blockIds, isClosed: isClosed, in: thread)
        return next
    }

    private func track(_ blockIds: Set<String>, isClosed: Bool, in thread: GenUiThread) {
        var state = threads[thread] ?? ThreadState()
        guard isClosed || state.needsServerState else { return }
        if isClosed || !state.heldBlocks.isDisjoint(with: blockIds) { state.hold(blockIds) }
        state.epoch += 1
        threads[thread] = state
    }

    public func beginSubmission(_ thread: GenUiThread, blockId: String) -> Bool {
        var state = threads[thread] ?? ThreadState()
        guard !state.isHeld(blockId), state.inFlightBlocks.insert(blockId).inserted else { return false }
        threads[thread] = state
        return true
    }

    public func finishSubmission(_ thread: GenUiThread, blockId: String, accepted: Bool) {
        guard var state = threads[thread] else { return }
        state.inFlightBlocks.remove(blockId)
        state.restoredBlocks.remove(blockId)
        if accepted { state.submittedBlocks.insert(blockId) } else { state.hold([blockId]) }
        state.epoch += 1
        threads[thread] = state
    }

    public func beginRecovery(_ thread: GenUiThread) -> RecoveryTicket? {
        guard var state = threads[thread], state.needsServerState else { return nil }
        state.request += 1
        threads[thread] = state
        return RecoveryTicket(thread: thread, epoch: state.epoch, request: state.request)
    }

    public func finishRecovery(_ ticket: RecoveryTicket, with list: GenUiCardList) -> Bool {
        guard var state = threads[ticket.thread], state.epoch == ticket.epoch, state.request == ticket.request,
              list.botId == ticket.thread.botId else { return false }
        let openBlocks = Set(list.cards.filter(\.isOpen).map(\.blockId))
            .subtracting(state.submittedBlocks)
            .subtracting(state.inFlightBlocks)
        state.heldBlocks.subtract(openBlocks)
        state.restoredBlocks = state.isThreadHeld ? openBlocks : []
        threads[ticket.thread] = state
        return true
    }
}

extension GenUiActivityEvent {
    var isRejected: Bool { change == .rejectedSnapshot || change == .rejectedUpdate }

    func names(_ activity: AgUiActivityItem) -> Bool {
        GenUiActivityMapper.isGenUi(activity.activityType) && activity.id.utf8.elementsEqual(messageId.utf8)
    }

    func blockIds(in state: AgUiSessionState) -> Set<String> {
        var ids = Set(state.activities.filter(names).compactMap(\.submissionBlockId))
        if let named = GenUiActivityMapper.blockId(ofMessage: messageId) { ids.insert(named) }
        return ids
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
