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
    @ObservationIgnored private(set) var task: Task<Void, Never>?
    @ObservationIgnored private var ticket = 0
    @ObservationIgnored private var suspended = false
    @ObservationIgnored private var access: (any PersonalDraftAccess)?

    var grant: PersonalAssistGrant? {
        guard gate.stage == .open, let settings else { return nil }
        return PersonalAssistGrant(generation: gate.generation, settings: settings)
    }

    var failure: String? {
        guard case let .failed(step) = gate.stage else { return nil }
        if step == .permission, editor.opened { return "접근 권한을 확인하지 못해 초안을 숨겼어요." }
        return exampleNotice ?? "예문 설정을 확인하지 못했어요."
    }

    var announcement: String? { grant == nil ? nil : editor.status }
    var canChangeExamples: Bool { grant != nil && (work == nil || work == .apply) }
    var canRequest: Bool { grant != nil && work == nil }

    func attach(_ access: any PersonalDraftAccess, suspended: Bool) {
        self.access = access
        self.suspended = suspended
        refresh()
    }

    func detach() {
        revokeAccess()
        access = nil
    }

    func refresh() {
        gate.advance()
        if work == .load || work == .check { stop() }
        pump()
    }

    func retry() {
        guard case .failed = gate.stage else { return }
        refresh()
    }

    func suspend() {
        suspended = true
        gate.advance()
        switch work {
        case .load, .check:
            stop()
        case .create:
            stop()
            editor.interruptCreate()
        case .apply:
            stop()
            editor.state?.cancel()
        case .examples, nil:
            break
        }
    }

    func resume() {
        guard suspended else { return }
        suspended = false
        refresh()
    }

    func stylesChanged() {
        if work == .apply { stop() }
        editor.state?.examplesChanged()
        refresh()
    }

    func revokeAccess() {
        stop()
        gate.advance()
        deny(at: gate.generation)
    }

    func open(_ grant: PersonalAssistGrant) { replaceEditor(grant, opened: true) }

    func close(_ grant: PersonalAssistGrant) { replaceEditor(grant, opened: false) }

    func type(_ text: String, as grant: PersonalAssistGrant) {
        guard owns(grant) else { return }
        editor.type(text)
    }

    func typeExample(_ text: String, as grant: PersonalAssistGrant) {
        guard owns(grant), work != .examples, !text.utf8.elementsEqual(exampleText.utf8) else { return }
        exampleText = text
        exampleNotice = nil
    }

    func edit(at: PersonalDraftVersion, _ text: String) {
        guard editor.state?.edit(at: at, text) == true else { return }
        if work == .apply { stop() }
        pump()
    }

    func undo(_ grant: PersonalAssistGrant, at: PersonalDraftVersion) {
        guard admits(grant) else { return }
        editor.state?.undo(at: at)
    }

    func cancelApply() {
        guard work == .apply else { return }
        stop()
        editor.state?.cancel()
        pump()
    }

    func create(_ grant: PersonalAssistGrant) {
        guard admits(grant), work == nil, let access, let settings,
              let call = editor.beginCreate(settings) else { return }
        let generation = gate.generation
        run(.create) {
            let source = try await access.createPersonalDraft(settings, key: call.key, input: call.input)
            guard source.identity == settings.identity else { throw PersonalDraftFailure.denied }
            return source
        } finish: { authority, result in
            authority.settle(result, at: generation) { $0.finishCreate($1) }
        }
    }

    func apply(_ grant: PersonalAssistGrant, at: PersonalDraftVersion) {
        guard admits(grant), work == nil, let access, let settings,
              at.source.identity == settings.identity, editor.state?.start(at: at) == true else { return }
        let generation = gate.generation
        run(.apply) {
            try await access.applyPersonalStyle(settings, to: at.source)
        } finish: { authority, result in
            authority.settle(result, at: generation) { $0.state?.finish(at: at, $1) }
        }
    }

    func save(_ grant: PersonalAssistGrant) {
        guard let settings, settings.canSave(exampleText) else { return }
        change(grant, .save(settings, exampleText), unconfirmed: "예문 저장 결과를 확인하지 못했어요.")
    }

    func revokeExamples(_ grant: PersonalAssistGrant) {
        guard let settings else { return }
        change(grant, .revoke(settings), unconfirmed: "예문 철회 결과를 확인하지 못했어요.")
    }

    private func admits(_ grant: PersonalAssistGrant) -> Bool {
        gate.stage == .open && grant.generation == gate.generation
    }

    private func owns(_ grant: PersonalAssistGrant) -> Bool {
        grant.settings.identity == settings?.identity
    }

    private func replaceEditor(_ grant: PersonalAssistGrant, opened: Bool) {
        guard admits(grant) else { return }
        if work == .create || work == .apply { stop() }
        editor = PersonalDraftEditor(opened: opened)
    }

    private func wipe() {
        editor = PersonalDraftEditor()
        exampleText = ""
        exampleNotice = nil
        settings = nil
    }

    private func deny(at generation: Int) {
        wipe()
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

    private func change(_ grant: PersonalAssistGrant, _ action: ReplyStyleAction, unconfirmed: String) {
        guard admits(grant), canChangeExamples, let access else { return }
        cancelApply()
        exampleNotice = nil
        let generation = gate.generation
        run(.examples) {
            try await access.replyStyle(action)
        } finish: { authority, result in
            switch result {
            case let .success(latest):
                guard latest.identity == authority.settings?.identity else {
                    authority.wipe()
                    authority.gate.advance()
                    return
                }
                authority.exampleText = ""
                authority.editor.state?.examplesChanged()
                if generation == authority.gate.generation { authority.settings = latest }
            case let .failure(error):
                let cause = error as? ReplyStyleFailure
                if cause == .denied {
                    authority.deny(at: generation)
                } else if cause == .rejected {
                    authority.exampleNotice = "예문을 저장하지 못했어요. 입력 내용을 확인하세요."
                } else {
                    authority.exampleNotice = unconfirmed
                    authority.editor.state?.examplesChanged()
                    authority.gate.advance()
                }
            }
        }
    }

    private func pump() {
        guard let access, !suspended, work == nil else { return }
        let generation = gate.generation
        switch gate.stage {
        case .needsSettings:
            run(.load) {
                try await access.replyStyle(.load)
            } finish: { authority, result in
                switch result {
                case let .success(latest):
                    guard authority.gate.settingsLoaded(at: generation) else { return }
                    if authority.settings?.identity != latest.identity { authority.wipe() }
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
        task?.cancel()
        task = nil
        work = nil
    }

    private func run<T: Sendable>(
        _ next: Work,
        _ operation: @escaping @Sendable () async throws -> T,
        finish: @escaping @MainActor (PersonalAssistAuthority, Result<T, any Error>) -> Void
    ) {
        stop()
        let mine = ticket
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
            self.work = nil
            finish(self, result)
            self.pump()
        }
    }
}
