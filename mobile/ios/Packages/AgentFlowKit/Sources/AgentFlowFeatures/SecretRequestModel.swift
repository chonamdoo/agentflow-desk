import AgentFlowDomain
import Foundation
import Observation
#if canImport(UIKit)
import UIKit
#endif

@MainActor
enum SecretScreenCapture {
    #if canImport(UIKit)
    static let didChange = UIScreen.capturedDidChangeNotification
    #endif

    static func isActive() -> Bool {
        #if canImport(UIKit)
        let screens = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.screen }
        return UIScreen.main.isCaptured || screens.contains(where: \.isCaptured)
        #else
        return false
        #endif
    }
}

struct SecretRequestContext: Hashable {
    let sessionId: String
    let authContextKey: String?
    let isReadOnly: Bool
    let isArchived: Bool
    let isClosed: Bool
    let blockedReason: String?

    var deviceLock: SecretRequestLock? {
        if isReadOnly { return .readOnly }
        return isArchived ? .replayed : nil
    }

    static func blockedReason(isConnected: Bool, estopActive: Bool, hostMode: HostMode?) -> String? {
        if !isConnected { return "연결이 끊겨 비밀 값을 넣을 수 없어요. 다시 연결한 뒤 넣어 주세요." }
        if estopActive { return "전체 정지 중에는 비밀 값을 넣을 수 없어요." }
        if hostMode == .quarantine || hostMode == .adopting { return "호스트 점검 중에는 비밀 값을 넣을 수 없어요." }
        return nil
    }
}

@MainActor
@Observable
final class SecretRequestModel {
    private struct FieldKey: Hashable {
        let requestId: String
        let field: String
    }

    private(set) var state = SecretRequestState()
    private(set) var isScreenCaptured = false
    private(set) var blockedReason: String?
    private var drafts: [FieldKey: String] = [:]
    private var revealed: Set<FieldKey> = []
    @ObservationIgnored private var context: SecretRequestContext?
    @ObservationIgnored private var repository: (any SecretRequestRepository)?
    @ObservationIgnored private var epoch = 0
    @ObservationIgnored private let reducer = SecretRequestReducer()
    @ObservationIgnored private let screenCapture: @MainActor () -> Bool

    init(screenCapture: @escaping @MainActor () -> Bool = SecretScreenCapture.isActive) {
        self.screenCapture = screenCapture
    }

    var holdsPlaintext: Bool { !drafts.isEmpty }

    func open(_ next: SecretRequestContext, repository: (any SecretRequestRepository)?) {
        let previous = context
        context = next
        self.repository = repository
        blockedReason = next.blockedReason
        if previous?.sessionId != next.sessionId || previous?.authContextKey != next.authContextKey || next.isClosed {
            epoch += 1
            send(.close)
        }
        captureChanged()
        guard !next.isClosed else { return }
        send(.open(sessionId: next.sessionId, deviceLock: next.deviceLock))
    }

    func refresh() {
        guard repository != nil else { return }
        send(.refresh)
    }

    func receive(_ event: DeskSessionEvent) {
        guard case .secretRequestUpdated(let update) = event else { return }
        send(.updated(update))
    }

    func captureChanged() {
        isScreenCaptured = screenCapture()
        if isScreenCaptured { hideRevealed() }
    }

    func hideRevealed() {
        revealed = []
    }

    func discardPlaintext() {
        drafts = [:]
        revealed = []
    }

    func value(_ requestId: String, _ field: String) -> String {
        drafts[FieldKey(requestId: requestId, field: field)] ?? ""
    }

    func setValue(_ value: String, _ requestId: String, _ field: String) {
        guard canEdit(requestId) else { return }
        drafts[FieldKey(requestId: requestId, field: field)] = value.isEmpty ? nil : value
    }

    func isRevealed(_ requestId: String, _ field: String) -> Bool {
        revealed.contains(FieldKey(requestId: requestId, field: field))
    }

    func toggleReveal(_ requestId: String, _ field: String) {
        guard canEdit(requestId) else { return }
        revealed.formSymmetricDifference([FieldKey(requestId: requestId, field: field)])
    }

    func canDecline(_ requestId: String) -> Bool {
        blockedReason == nil && state.submittingId == nil && state.acceptsInput(requestId)
    }

    func canEdit(_ requestId: String) -> Bool {
        !isScreenCaptured && canDecline(requestId)
    }

    func canSave(_ request: SecretRequest) -> Bool {
        canEdit(request.id) && request.fields.allSatisfy { $0.isOptional || !isBlank(value(request.id, $0.name)) }
    }

    func save(_ request: SecretRequest) {
        captureChanged()
        guard canSave(request) else { return }
        var values: [String: String] = [:]
        for field in request.fields {
            let typed = value(request.id, field.name)
            if !isBlank(typed) { values[field.name] = typed }
        }
        answer(.save(SecretRequestValues(values)), requestId: request.id)
    }

    func decline(_ request: SecretRequest) {
        guard canDecline(request.id) else { return }
        answer(.decline, requestId: request.id)
    }

    private func isBlank(_ text: String) -> Bool {
        text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private func answer(_ answer: SecretRequestAnswer, requestId: String) {
        guard let repository else { return }
        send(.submitting(requestId: requestId))
        let sessionId = state.sessionId, startedAt = epoch, isReadOnly = context?.isReadOnly == true
        Task { [weak self] in
            let outcome: SecretRequestIntent
            do {
                outcome = .answered(
                    requestId: requestId,
                    status: try await repository.answerSecretRequest(sessionId: sessionId, requestId: requestId, answer: answer)
                )
            } catch {
                outcome = .refused(requestId: requestId, SecretRequestFailure(error, isReadOnly: isReadOnly))
            }
            guard let self, self.epoch == startedAt else { return }
            self.send(outcome)
        }
    }

    private func send(_ intent: SecretRequestIntent) {
        let result = reducer.reduce(state: state, intent: intent)
        if state != result.state { state = result.state }
        drafts = drafts.filter { state.acceptsInput($0.key.requestId) }
        revealed = revealed.filter { state.acceptsInput($0.requestId) }
        for case .fetch(let sessionId, let generation) in result.effects {
            fetch(sessionId: sessionId, generation: generation)
        }
    }

    private func fetch(sessionId: String, generation: Int) {
        guard let repository else { return }
        let isReadOnly = context?.isReadOnly == true
        Task { [weak self] in
            do {
                let requests = try await repository.fetchSecretRequests(sessionId: sessionId)
                self?.send(.loaded(requests, generation: generation))
            } catch {
                self?.send(.loadFailed(SecretRequestFailure(error, isReadOnly: isReadOnly), generation: generation))
            }
        }
    }
}
