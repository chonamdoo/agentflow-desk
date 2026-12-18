import AgentFlowData
import Foundation
import Observation

struct PersonalDraftVersion: Equatable {
    let source: PersonalDraftSource
    fileprivate(set) var revision = 0
}

struct PersonalDraftState {
    enum Phase { case ready, pending, applied, closed }

    enum Notice {
        case noExamples, examplesChanged, unconfirmed, expired, unverified, cancelled, failed

        var text: String {
            switch self {
            case .noExamples: "저장한 예문이 없어요. 예문을 저장한 뒤 적용해 주세요."
            case .examplesChanged: "예문이 바뀌어 적용하지 않았어요. 초안을 유지해요."
            case .unconfirmed: "적용 결과를 확인하지 못했어요. 다시 적용해 주세요."
            case .expired: "이 초안에는 더 이상 말투를 적용할 수 없어요."
            case .unverified: "내용이 그대로인지 확인하지 못해 적용하지 않았어요. 원래 초안을 유지해요."
            case .cancelled: "적용을 취소했어요. 원래 초안을 유지해요."
            case .failed: "말투를 적용하지 못했어요. 원래 초안을 유지해요."
            }
        }
    }

    private(set) var version: PersonalDraftVersion
    private(set) var body: String
    private(set) var phase = Phase.ready
    private(set) var notice: Notice?
    private var original: String?
    private var examples: [String]?
    private var typingStart = 0

    init(_ source: PersonalDraftSource) {
        version = PersonalDraftVersion(source: source)
        body = source.body
    }

    private mutating func write(_ text: String, _ next: Phase, _ message: Notice? = nil) {
        version.revision += 1
        typingStart = version.revision
        body = text
        phase = next
        notice = message
        original = nil
        examples = nil
    }

    private mutating func restore(_ message: Notice?) {
        guard phase == .applied, let original else { return }
        write(original, .closed, message)
    }

    @discardableResult
    mutating func edit(at: PersonalDraftVersion, _ text: String) -> Bool {
        guard at.source == version.source, (typingStart...version.revision).contains(at.revision),
              !text.utf8.elementsEqual(body.utf8) else { return false }
        write(text, .closed)
        typingStart = at.revision
        return true
    }

    mutating func start(at: PersonalDraftVersion) -> Bool {
        guard phase == .ready, at == version else { return false }
        phase = .pending
        notice = nil
        return true
    }

    mutating func finish(at: PersonalDraftVersion, _ result: Result<StyledPersonalDraft, PersonalDraftFailure>) {
        guard phase == .pending, at == version else { return }
        switch result {
        case let .success(styled):
            let before = body
            write(styled.body, .applied)
            original = before
            examples = styled.examples
        case let .failure(failure):
            let next: Notice = switch failure {
            case .unconfirmed, .refused("style_pending"), .refused("draft_pending"): .unconfirmed
            case .refused("style_unavailable"): .noExamples
            case .refused("style_changed"): .examplesChanged
            case .refused("draft_expired"), .refused("draft_not_found"): .expired
            case .refused("style_facts_unverified"): .unverified
            default: .failed
            }
            phase = next == .unconfirmed || next == .noExamples ? .ready : .closed
            notice = next
        }
    }

    mutating func undo(at: PersonalDraftVersion) {
        guard at == version else { return }
        restore(nil)
    }

    mutating func cancel() {
        guard phase == .pending else { return }
        phase = .closed
        notice = .cancelled
    }

    mutating func examplesChanged() {
        if phase == .pending {
            phase = .closed
            notice = .examplesChanged
        } else {
            restore(.examplesChanged)
        }
    }

    mutating func rechecked(at: PersonalDraftVersion, _ current: [String]) {
        guard at == version, phase == .applied, current != examples else { return }
        restore(.examplesChanged)
    }
}

struct PersonalDraftRequest {
    private var pending: (key: String, input: String)?

    mutating func key(for input: String) -> String {
        if let pending, pending.input.utf8.elementsEqual(input.utf8) { return pending.key }
        let key = UUID().uuidString.lowercased()
        pending = (key, input)
        return key
    }

    mutating func settle(_ failure: PersonalDraftFailure) -> Bool {
        if [PersonalDraftFailure.unconfirmed, .invalidReply, .refused("draft_pending")].contains(failure) { return false }
        pending = nil
        return true
    }
}

@MainActor
@Observable
final class PersonalDraftEditor {
    static let unconfirmedRequest = "초안 결과를 확인하지 못했어요. 초안 만들기를 누르면 같은 요청을 다시 확인해요."

    private(set) var opened = false
    private(set) var input = ""
    private(set) var creating = false
    private(set) var requestNotice: String?
    private(set) var state: PersonalDraftState?
    private(set) var confirmed = true
    private(set) var denials = 0
    private(set) var recheckFailed = false
    private(set) var examplesLocked = false
    @ObservationIgnored private var suspended = false
    @ObservationIgnored private var owner: ReplyStyleContext?
    @ObservationIgnored private var request = PersonalDraftRequest()
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var deferredCheck: (access: any PersonalDraftAccess, settings: ReplyStyleSettings)?
    @ObservationIgnored private(set) var loadQueued = false

    func admitLoad(busy: Bool) -> Bool {
        loadQueued = busy || suspended
        return !loadQueued
    }

    func dropQueuedLoad() { loadQueued = false }

    @discardableResult
    func bind(_ settings: ReplyStyleSettings) -> Bool {
        let changed = owner != nil && owner != settings.identity
        owner = settings.identity
        if changed { clear() }
        return changed
    }

    private func stop() {
        task?.cancel()
        task = nil
    }

    private func runDeferredCheck() {
        guard let next = deferredCheck else { return }
        deferredCheck = nil
        recheck(next.access, next.settings)
    }

    func reopen(_ open: Bool) {
        stop()
        deferredCheck = nil
        recheckFailed = false
        request = PersonalDraftRequest()
        opened = open
        input = ""
        creating = false
        requestNotice = nil
        state = nil
        confirmed = true
    }

    func clear() { reopen(false) }

    func type(_ text: String) {
        guard opened, !creating, state == nil, !text.utf8.elementsEqual(input.utf8) else { return }
        input = text
        requestNotice = nil
    }

    func create(_ access: any PersonalDraftAccess, _ settings: ReplyStyleSettings) {
        guard owner == settings.identity, !suspended, confirmed, opened, !creating, state == nil,
              settings.canRequestDraft(input) else { return }
        let text = input
        let key = request.key(for: text)
        creating = true
        requestNotice = nil
        run {
            try await access.createPersonalDraft(settings, key: key, input: text)
        } finish: { editor, result in
            editor.creating = false
            switch result {
            case let .success(source):
                guard source.identity == settings.identity else {
                    editor.clear()
                    return
                }
                editor.request = PersonalDraftRequest()
                editor.input = ""
                editor.state = PersonalDraftState(source)
            case let .failure(failure):
                if !editor.request.settle(failure) {
                    editor.requestNotice = Self.unconfirmedRequest
                } else if failure == .rejected {
                    editor.requestNotice = "이 내용으로 초안을 만들 수 없어요. 민감한 내용과 글자 수를 확인해 주세요."
                } else {
                    editor.requestNotice = "초안을 만들지 못했어요. 다시 시도해 주세요."
                }
            }
        }
    }

    func edit(at: PersonalDraftVersion, _ text: String) {
        let pending = state?.phase == .pending
        guard state?.edit(at: at, text) == true else { return }
        if pending {
            stop()
            runDeferredCheck()
        }
    }

    func apply(_ access: any PersonalDraftAccess, _ settings: ReplyStyleSettings, at: PersonalDraftVersion) {
        guard owner == settings.identity, !suspended, confirmed, !examplesLocked,
              state?.start(at: at) == true else { return }
        run {
            try await access.applyPersonalStyle(settings, to: at.source)
        } finish: { editor, result in
            editor.state?.finish(at: at, result)
        }
    }

    func undo(at: PersonalDraftVersion) { state?.undo(at: at) }

    func cancelApply() {
        guard state?.phase == .pending else { return }
        stop()
        state?.cancel()
        runDeferredCheck()
    }

    func beginExamplesChange() {
        examplesLocked = true
        cancelApply()
    }

    func endExamplesChange() { examplesLocked = false }

    func examplesChanged() {
        let pending = state?.phase == .pending
        if pending { stop() }
        state?.examplesChanged()
        if pending { runDeferredCheck() }
    }

    func hide() {
        stop()
        deferredCheck = nil
        recheckFailed = false
        if creating {
            creating = false
            requestNotice = Self.unconfirmedRequest
        }
        state?.cancel()
        if opened { confirmed = false }
    }

    func suspend() {
        suspended = true
        hide()
    }

    @discardableResult
    func resume() -> Bool {
        defer { suspended = false }
        return suspended
    }

    func refresh(_ access: any PersonalDraftAccess, _ settings: ReplyStyleSettings?, load: () -> Void) {
        guard !suspended else { return }
        if opened, !loadQueued, let settings {
            recheck(access, settings)
        } else {
            if opened {
                if !creating, state?.phase != .pending { stop() }
                confirmed = false
                recheckFailed = false
            }
            load()
        }
    }

    func recheck(_ access: any PersonalDraftAccess, _ settings: ReplyStyleSettings) {
        guard owner == settings.identity, !suspended, opened else { return }
        confirmed = false
        recheckFailed = false
        guard !creating, state?.phase != .pending else {
            deferredCheck = (access, settings)
            return
        }
        let at = state?.version
        run {
            try await access.personalExamples(settings)
        } finish: { editor, result in
            switch result {
            case let .success(examples):
                if let at { editor.state?.rechecked(at: at, examples) }
                editor.confirmed = true
            case .failure:
                editor.recheckFailed = true
            }
        }
    }

    private func run<T: Sendable>(
        _ operation: @escaping @Sendable () async throws -> T,
        finish: @escaping @MainActor (PersonalDraftEditor, Result<T, PersonalDraftFailure>) -> Void
    ) {
        task?.cancel()
        task = Task { [weak self] in
            let result: Result<T, PersonalDraftFailure>
            do {
                try Task.checkCancellation()
                result = .success(try await operation())
            } catch {
                result = .failure(error as? PersonalDraftFailure ?? .unconfirmed)
            }
            guard let self, !Task.isCancelled else { return }
            if case .failure(.denied) = result {
                self.clear()
                self.denials += 1
            } else {
                finish(self, result)
                self.runDeferredCheck()
            }
        }
    }
}
