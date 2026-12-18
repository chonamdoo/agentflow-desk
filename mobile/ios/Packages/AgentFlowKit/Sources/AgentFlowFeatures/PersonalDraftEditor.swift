import AgentFlowData
import Foundation

struct PersonalDraftVersion: Equatable {
    let source: PersonalDraftSource
    fileprivate(set) var revision = 0
}

struct PersonalDraftState {
    enum Phase { case ready, pending, applied, closed }

    enum Notice {
        case noExamples, examplesChanged, unconfirmed, expired, unverified, cancelled, unsent, failed

        var text: String {
            switch self {
            case .noExamples: "저장한 예문이 없어요. 예문을 저장한 뒤 적용해 주세요."
            case .examplesChanged: "예문이 바뀌어 적용하지 않았어요. 초안을 유지해요."
            case .unconfirmed: "적용 결과를 확인하지 못했어요. 다시 적용해 주세요."
            case .expired: "이 초안에는 더 이상 말투를 적용할 수 없어요."
            case .unverified: "내용이 그대로인지 확인하지 못해 적용하지 않았어요. 원래 초안을 유지해요."
            case .cancelled: "적용을 취소했어요. 원래 초안을 유지해요."
            case .unsent: "접근 권한을 다시 확인하느라 적용을 요청하지 않았어요. 다시 적용해 주세요."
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

    func acceptsEdit(at: PersonalDraftVersion) -> Bool {
        at.source == version.source && (typingStart...version.revision).contains(at.revision)
    }

    @discardableResult
    mutating func edit(at: PersonalDraftVersion, _ text: String) -> Bool {
        guard acceptsEdit(at: at) else { return false }
        let changed = !text.utf8.elementsEqual(body.utf8)
        if changed { write(text, .closed) }
        typingStart = at.revision
        return changed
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

    mutating func withdraw() {
        guard phase == .pending else { return }
        phase = .ready
        notice = .unsent
    }

    mutating func examplesChanged() {
        if phase == .pending {
            phase = .closed
            notice = .examplesChanged
        } else {
            restore(.examplesChanged)
        }
    }

    mutating func rechecked(_ current: [String]) {
        guard phase == .applied, current != examples else { return }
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

struct PersonalDraftEditor {
    static let unconfirmedRequest = "초안 결과를 확인하지 못했어요. 초안 만들기를 누르면 같은 요청을 다시 확인해요."

    static let unsentRequest = "접근 권한을 다시 확인하느라 초안을 요청하지 않았어요. 초안 만들기를 다시 눌러 주세요."

    let opened: Bool
    private(set) var input = ""
    private(set) var creating = false
    private(set) var requestNotice: String?
    var state: PersonalDraftState?
    private var request = PersonalDraftRequest()

    init(opened: Bool = false) { self.opened = opened }

    var status: String? {
        guard let state else { return creating ? "초안을 만들고 있어요." : requestNotice }
        switch state.phase {
        case .pending: return "말투를 적용하고 있어요."
        case .applied: return "이 초안에 말투를 적용했어요."
        case .ready, .closed: return state.notice?.text
        }
    }

    mutating func type(_ text: String) {
        guard opened, !creating, state == nil, !text.utf8.elementsEqual(input.utf8) else { return }
        input = text
        requestNotice = nil
    }

    mutating func beginCreate(_ settings: ReplyStyleSettings) -> (key: String, input: String)? {
        guard opened, !creating, state == nil, settings.canRequestDraft(input) else { return nil }
        creating = true
        requestNotice = nil
        return (request.key(for: input), input)
    }

    mutating func interruptCreate(sent: Bool) {
        guard creating else { return }
        creating = false
        requestNotice = sent ? Self.unconfirmedRequest : Self.unsentRequest
    }

    mutating func finishCreate(_ result: Result<PersonalDraftSource, PersonalDraftFailure>) {
        guard creating else { return }
        creating = false
        switch result {
        case let .success(source):
            request = PersonalDraftRequest()
            input = ""
            state = PersonalDraftState(source)
        case let .failure(failure):
            if !request.settle(failure) {
                requestNotice = Self.unconfirmedRequest
            } else if failure == .rejected {
                requestNotice = "이 내용으로 초안을 만들 수 없어요. 민감한 내용과 글자 수를 확인해 주세요."
            } else {
                requestNotice = "초안을 만들지 못했어요. 다시 시도해 주세요."
            }
        }
    }
}
