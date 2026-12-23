import AgentFlowData
import AgentFlowDomain
import Foundation
import Observation

@MainActor
@Observable
final class SessionFileRestore {
    enum Reading: Equatable {
        case loading
        case failed(String)
        case loaded(FileRestoreTimeline)
    }

    struct Outcome: Identifiable, Equatable {
        let id = UUID()
        let point: FileRestorePoint
        let result: FileRestoreResult
    }

    let viewOnly: Bool
    private(set) var isOpen = false
    private(set) var reading = Reading.loading
    private(set) var chosen: FileRestorePoint?
    private(set) var confirming: FileRestorePoint?
    private(set) var isRunning = false
    private(set) var outcome: Outcome?
    @ObservationIgnored private var waitingForSheet: FileRestorePoint?
    @ObservationIgnored private var asked: FileRestorePoint?
    @ObservationIgnored private var readTask: Task<Void, Never>?
    @ObservationIgnored private let sessionID: String
    @ObservationIgnored private let service: @MainActor () -> (any FileRestoreService)?
    @ObservationIgnored private let onSignedOut: @MainActor () -> Void

    init(
        sessionID: String, viewOnly: Bool,
        service: @escaping @MainActor () -> (any FileRestoreService)?,
        onSignedOut: @escaping @MainActor () -> Void = {}
    ) {
        self.sessionID = sessionID
        self.viewOnly = viewOnly
        self.service = service
        self.onSignedOut = onSignedOut
    }

    var isIdle: Bool { !isRunning && outcome == nil }

    @discardableResult
    func open() -> Task<Void, Never>? {
        guard !isRunning else { return nil }
        isOpen = true
        reading = .loading
        chosen = nil
        confirming = nil
        waitingForSheet = nil
        asked = nil
        readTask?.cancel()
        let task = Task { await read() }
        readTask = task
        return task
    }

    private func read() async {
        guard let service = self.service() else {
            reading = .failed(FileRestoreReason.signedOut)
            return
        }
        do {
            let timeline = try await service.timeline(sessionID: sessionID)
            guard !Task.isCancelled else { return }
            reading = .loaded(timeline)
        } catch {
            guard !Task.isCancelled else { return }
            if case DomainError.unauthorized = error { onSignedOut() }
            reading = .failed(FileRestoreReason.reading(error))
        }
    }

    func close() {
        guard isOpen else { return }
        readTask?.cancel()
        isOpen = false
        chosen = nil
    }

    func choose(_ point: FileRestorePoint) {
        chosen = point
    }

    func ask() {
        guard !viewOnly, let chosen else { return }
        waitingForSheet = chosen
        close()
    }

    func sheetClosed() {
        guard let point = waitingForSheet else { return }
        waitingForSheet = nil
        asked = point
        confirming = point
    }

    func alertClosed() {
        confirming = nil
    }

    func cancel() {
        confirming = nil
        asked = nil
    }

    func leave() {
        close()
        waitingForSheet = nil
        cancel()
    }

    @discardableResult
    func confirm() -> Task<Void, Never>? {
        guard !isRunning, let point = asked else { return nil }
        asked = nil
        confirming = nil
        outcome = nil
        isRunning = true
        return Task {
            let result = await send(point)
            isRunning = false
            outcome = Outcome(point: point, result: result)
        }
    }

    private func send(_ point: FileRestorePoint) async -> FileRestoreResult {
        guard let service = self.service() else { return .refused(FileRestoreReason.signedOut) }
        do {
            return try await service.restore(sessionID: sessionID, turnID: point.turnID)
        } catch DomainError.unauthorized {
            onSignedOut()
            return .refused(FileRestoreReason.signedOut)
        } catch {
            return .unknown
        }
    }

    func acknowledge() {
        outcome = nil
    }
}

@MainActor
final class FileRestoreWorks {
    static let shared = FileRestoreWorks()

    struct Computer: Hashable {
        let id: String
        let baseURL: URL
        let environmentId: String?
        let scope: MobileScope
        let pairedGeneration: UInt64

        init?(_ state: ConnectionState) {
            guard let profile = state.activeProfile else { return nil }
            id = profile.id
            baseURL = profile.baseURL
            environmentId = profile.environmentId
            scope = profile.scope
            pairedGeneration = state.pairedGeneration
        }
    }

    private struct Target: Hashable {
        let connection: ObjectIdentifier
        let computer: Computer
        let sessionID: String
    }

    private var works: [Target: SessionFileRestore] = [:]

    func work(
        for connection: ConnectionStore, sessionID: String,
        service: (@MainActor () -> (any FileRestoreService)?)? = nil
    ) -> SessionFileRestore? {
        guard let computer = Computer(connection.state) else { return nil }
        let target = Target(connection: ObjectIdentifier(connection), computer: computer, sessionID: sessionID)
        if let work = works[target] { return work }
        works = works.filter { $0.key.computer == computer || !$0.value.isIdle }
        let work = SessionFileRestore(
            sessionID: sessionID,
            viewOnly: computer.scope == .readonly,
            service: {
                guard Computer(connection.state) == computer else { return nil }
                if let service { return service() }
                return connection.state.workspace?.fileRestoreClient()
            },
            onSignedOut: {
                if Computer(connection.state) == computer { connection.send(.sessionUnauthorized) }
            }
        )
        works[target] = work
        return work
    }
}
