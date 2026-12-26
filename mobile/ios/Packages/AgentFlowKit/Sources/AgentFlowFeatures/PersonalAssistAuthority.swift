import AgentFlowData
import Foundation
import Observation

struct PersonalAssistGate: Equatable {
    enum Step { case settings, permission }
    enum Stage: Equatable { case needsSettings, needsPermission, open, failed(Step), denied }

    private(set) var generation = 0
    private(set) var stage = Stage.denied

    mutating func advance() {
        generation += 1
        stage = .needsSettings
    }

    mutating func settingsLoaded(at: Int) -> Bool {
        guard at == generation, stage == .needsSettings else { return false }
        stage = .needsPermission
        return true
    }

    mutating func permissionConfirmed(at: Int) -> Bool {
        guard at == generation, stage == .needsPermission else { return false }
        stage = .open
        return true
    }

    mutating func fail(at: Int) {
        guard at == generation else { return }
        switch stage {
        case .needsSettings: stage = .failed(.settings)
        case .needsPermission: stage = .failed(.permission)
        case .open, .failed, .denied: break
        }
    }

    mutating func deny(at: Int) {
        guard at == generation else { return }
        stage = .denied
    }
}

struct PersonalAssistGrant {
    let generation: Int
    let draftSerial: Int
    let settings: ReplyStyleSettings
}

@MainActor
@Observable
final class PersonalAssistAuthority {
    enum Work { case load, check, create, apply, examples }

    private(set) var gate = PersonalAssistGate()
    private(set) var editor = PersonalDraftEditor()
    private(set) var exampleText = ""
    private(set) var exampleNotice: String?
    private(set) var work: Work?
    private var settings: ReplyStyleSettings?
    private var draftSerial = 0
    @ObservationIgnored private(set) var task: Task<Void, Never>?
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var permit: PersonalSendPermit?
    @ObservationIgnored private var draftFloor = 0
    @ObservationIgnored private var exampleFloor = 0
    @ObservationIgnored private let requiresConnection: Bool
    @ObservationIgnored private var connected: Bool
    @ObservationIgnored private var suspended = false
    @ObservationIgnored private var access: (any PersonalDraftAccess)?

    init(requiresConnection: Bool = false) {
        self.requiresConnection = requiresConnection
        self.connected = !requiresConnection
    }

    var grant: PersonalAssistGrant? {
        guard gate.stage == .open, let settings else { return nil }
        return PersonalAssistGrant(generation: gate.generation, draftSerial: draftSerial, settings: settings)
    }

    var failure: String? {
        guard case let .failed(step) = gate.stage else { return nil }
        if step == .permission, editor.opened { return "접근 권한을 확인하지 못해 초안을 숨겼어요." }
        return "예문 설정을 확인하지 못했어요."
    }

    var applyOperation: Int? { work == .apply ? ticket : nil }

    var announcement: String? { grant == nil ? nil : editor.status }
    var canChangeExamples: Bool { grant != nil && (work == nil || work == .apply) }
    var canRequest: Bool { grant != nil && work == nil }

    func attach(_ access: any PersonalDraftAccess, suspended: Bool) {
        self.access = access
        self.suspended = suspended
        if connected {
            refresh()
        } else {
            revokeAccess()
        }
    }

    func detach() {
        connected = !requiresConnection
        revokeAccess()
        access = nil
    }

    func refresh() {
        guard connected else { return }
        gate.advance()
        stopUnsent()
        pump()
    }

    func retry() {
        guard connected, case .failed = gate.stage else { return }
        refresh()
    }

    func suspend() {
        suspended = true
        guard connected else { return }
        gate.advance()
        stopUnsent()
        switch work {
        case .create:
            stop()
            editor.interruptCreate(sent: true)
        case .apply:
            dropApply()
        case .load, .check, .examples, nil:
            break
        }
    }

    func resume() {
        guard suspended else { return }
        suspended = false
        refresh()
    }

    func stylesChanged() {
        guard connected else { return }
        if work == .apply { stop() }
        editor.state?.examplesChanged()
        refresh()
    }

    func handle(_ notice: PersonalAssistNotice) {
        switch notice {
        case .accessRevoked: revokeAccess()
        case .disconnected: disconnect()
        case .capabilityChanged: capabilityChanged()
        case .reconnected: reconnect()
        case .resync:
            if connected { refresh() }
        case .styleChanged: stylesChanged()
        }
    }

    func disconnect() {
        connected = false
        revokeAccess()
    }

    func reconnect() {
        connected = true
        capabilityChanged()
    }

    func capabilityChanged() {
        stop()
        gate.advance()
        if connected {
            wipe(acceptingFrom: gate.generation)
            pump()
        } else {
            deny(at: gate.generation)
        }
    }

    func revokeAccess() {
        stop()
        gate.advance()
        deny(at: gate.generation)
    }

    func open(_ grant: PersonalAssistGrant) {
        guard !editor.opened else { return }
        replaceEditor(grant, opened: true)
    }

    func discard(_ grant: PersonalAssistGrant) {
        guard editor.opened else { return }
        replaceEditor(grant, opened: true)
    }

    func close(_ grant: PersonalAssistGrant) {
        guard editor.opened else { return }
        replaceEditor(grant, opened: false)
    }

    func type(_ text: String, as grant: PersonalAssistGrant) {
        guard ownsDraft(grant) else { return }
        draftFloor = grant.generation
        editor.type(text)
    }

    func typeExample(_ text: String, as grant: PersonalAssistGrant) {
        guard owns(grant), grant.generation >= exampleFloor, work != .examples else { return }
        exampleFloor = grant.generation
        guard !text.utf8.elementsEqual(exampleText.utf8) else { return }
        exampleText = text
        exampleNotice = nil
    }

    func edit(_ text: String, as grant: PersonalAssistGrant, at: PersonalDraftVersion) {
        guard ownsDraft(grant), editor.state?.acceptsEdit(at: at) == true else { return }
        draftFloor = grant.generation
        guard editor.state?.edit(at: at, text) == true else { return }
        if work == .apply { stop() }
        pump()
    }

    func undo(_ grant: PersonalAssistGrant, at: PersonalDraftVersion) {
        guard admitsDraft(grant) else { return }
        draftFloor = grant.generation
        editor.state?.undo(at: at)
    }

    func cancelApply(_ operation: Int) {
        guard operation == applyOperation else { return }
        dropApply()
        pump()
    }

    func create(_ grant: PersonalAssistGrant) {
        guard admitsDraft(grant), work == nil, let access, let settings,
              let call = editor.beginCreate(settings) else { return }
        draftFloor = grant.generation
        let generation = gate.generation
        let permit = PersonalSendPermit()
        run(.create, permit) {
            let source = try await access.createPersonalDraft(settings, key: call.key, input: call.input, permit: permit)
            guard source.identity == settings.identity else { throw PersonalDraftFailure.denied }
            return source
        } finish: { authority, result in
            authority.settle(result, at: generation) { $0.finishCreate($1) }
        }
    }

    func apply(_ grant: PersonalAssistGrant, at: PersonalDraftVersion) {
        guard admitsDraft(grant), work == nil, let access, let settings,
              at.source.identity == settings.identity, editor.state?.start(at: at) == true else { return }
        draftFloor = grant.generation
        let generation = gate.generation
        let permit = PersonalSendPermit()
        run(.apply, permit) {
            try await access.applyPersonalStyle(settings, to: at.source, permit: permit)
        } finish: { authority, result in
            authority.settle(result, at: generation) { $0.state?.finish(at: at, $1) }
        }
    }

    func save(_ grant: PersonalAssistGrant) {
        guard let settings, settings.canSave(exampleText) else { return }
        let permit = PersonalSendPermit()
        change(
            grant, .save(settings, exampleText, permit), permit,
            rejected: "예문을 저장하지 못했어요. 입력 내용을 확인하세요.", unconfirmed: "예문 저장 결과를 확인하지 못했어요."
        )
    }

    func revokeExamples(_ grant: PersonalAssistGrant) {
        guard let settings else { return }
        let permit = PersonalSendPermit()
        change(grant, .revoke(settings, permit), permit, unconfirmed: "예문 철회 결과를 확인하지 못했어요.")
    }

    private func admits(_ grant: PersonalAssistGrant) -> Bool {
        gate.stage == .open && grant.generation == gate.generation
    }

    private func owns(_ grant: PersonalAssistGrant) -> Bool {
        grant.settings.identity == settings?.identity
    }

    private func admitsDraft(_ grant: PersonalAssistGrant) -> Bool {
        admits(grant) && grant.draftSerial == draftSerial
    }

    private func ownsDraft(_ grant: PersonalAssistGrant) -> Bool {
        owns(grant) && grant.draftSerial == draftSerial && grant.generation >= draftFloor
    }

    private func replaceEditor(_ grant: PersonalAssistGrant, opened: Bool) {
        guard admitsDraft(grant) else { return }
        if work == .create || work == .apply { stop() }
        draftFloor = max(draftFloor, grant.generation)
        if editor.opened { draftSerial += 1 }
        editor = PersonalDraftEditor(opened: opened)
    }

    private func wipe(acceptingFrom generation: Int) {
        draftFloor = max(draftFloor, generation)
        exampleFloor = max(exampleFloor, generation)
        draftSerial += 1
        editor = PersonalDraftEditor()
        exampleText = ""
        exampleNotice = nil
        settings = nil
    }

    private func deny(at generation: Int) {
        wipe(acceptingFrom: generation + 1)
        gate.deny(at: generation)
    }

    private func settle<T>(
        _ result: Result<T, any Error>, at generation: Int,
        _ record: (inout PersonalDraftEditor, Result<T, PersonalDraftFailure>) -> Void
    ) {
        let outcome: Result<T, PersonalDraftFailure> = result.mapError { ($0 as? PersonalDraftFailure) ?? .unconfirmed }
        if case .failure(.denied) = outcome {
            deny(at: generation)
            return
        }
        record(&editor, outcome)
        if case let .failure(cause) = outcome, cause == .unconfirmed || cause == .invalidReply {
            gate.advance()
        }
    }

    private func change(
        _ grant: PersonalAssistGrant, _ action: ReplyStyleAction, _ permit: PersonalSendPermit,
        rejected: String? = nil, unconfirmed: String
    ) {
        guard admits(grant), canChangeExamples, let access else { return }
        if work == .apply { dropApply() }
        exampleNotice = nil
        let generation = gate.generation
        run(.examples, permit) {
            try await access.replyStyle(action)
        } finish: { authority, result in
            switch result {
            case let .success(latest):
                let current = generation == authority.gate.generation
                authority.gate.advance()
                guard latest.identity == authority.settings?.identity else {
                    authority.wipe(acceptingFrom: authority.gate.generation)
                    return
                }
                authority.exampleText = ""
                authority.exampleFloor = authority.gate.generation
                authority.editor.state?.examplesChanged()
                if current { authority.settings = latest }
            case let .failure(error):
                let cause = error as? ReplyStyleFailure
                if cause == .denied {
                    authority.deny(at: generation)
                } else if cause == .rejected, let rejected {
                    authority.exampleNotice = rejected
                } else {
                    authority.exampleNotice = unconfirmed
                    authority.editor.state?.examplesChanged()
                    authority.gate.advance()
                }
            }
        }
    }

    private func pump() {
        guard let access, !suspended, connected, work == nil else { return }
        let generation = gate.generation
        switch gate.stage {
        case .needsSettings:
            run(.load) {
                try await access.replyStyle(.load)
            } finish: { authority, result in
                switch result {
                case let .success(latest):
                    guard authority.gate.settingsLoaded(at: generation) else { return }
                    if authority.settings?.identity != latest.identity { authority.wipe(acceptingFrom: generation) }
                    authority.settings = latest
                case let .failure(error):
                    if (error as? ReplyStyleFailure) == .denied {
                        authority.deny(at: generation)
                    } else {
                        authority.gate.fail(at: generation)
                    }
                }
            }
        case .needsPermission:
            guard let settings else { return }
            run(.check) {
                try await access.personalExamples(settings)
            } finish: { authority, result in
                switch result {
                case let .success(examples):
                    guard authority.gate.permissionConfirmed(at: generation) else { return }
                    authority.editor.state?.rechecked(examples)
                case let .failure(error):
                    if (error as? PersonalDraftFailure) == .denied {
                        authority.deny(at: generation)
                    } else {
                        authority.gate.fail(at: generation)
                    }
                }
            }
        case .open, .failed, .denied:
            break
        }
    }

    private func stop() {
        ticket += 1
        _ = permit?.withdraw()
        permit = nil
        task?.cancel()
        task = nil
        work = nil
    }

    private func dropApply() {
        stop()
        editor.state?.cancel()
    }

    private func stopUnsent() {
        guard let unsent = work, permit?.withdraw() ?? true else { return }
        stop()
        switch unsent {
        case .load, .check: break
        case .create: editor.interruptCreate(sent: false)
        case .apply: editor.state?.withdraw()
        case .examples: exampleNotice = "접근 권한을 다시 확인하느라 예문 변경을 요청하지 않았어요. 다시 눌러 주세요."
        }
    }

    private func run<T: Sendable>(
        _ next: Work,
        _ permit: PersonalSendPermit? = nil,
        _ operation: @escaping @Sendable () async throws -> T,
        finish: @escaping @MainActor (PersonalAssistAuthority, Result<T, any Error>) -> Void
    ) {
        stop()
        let mine = ticket
        self.permit = permit
        work = next
        task = Task { [weak self] in
            let result: Result<T, any Error>
            do {
                try Task.checkCancellation()
                result = .success(try await operation())
            } catch {
                result = .failure(error)
            }
            guard let self, self.ticket == mine else { return }
            self.task = nil
            self.permit = nil
            self.work = nil
            finish(self, result)
            self.pump()
        }
    }
}
