import AgentFlowDomain
import Foundation
import Observation

struct ComposerUsageState {
    struct Request: Equatable, Sendable {
        let scope: ComposerUsageScope
        fileprivate let id = UUID()

        func load(using repository: any ComposerUsageRepository) async -> ComposerUsage? {
            try? await repository.fetchContextUsage(for: scope)
        }
    }

    struct Reading {
        let usage: ComposerUsage
        var stale = false
    }

    private var scope: ComposerUsageScope?
    private var pending: Request?
    private var reading: Reading?

    func current(for key: ComposerUsageScope) -> Reading? {
        scope == key ? reading : nil
    }

    mutating func transition(to key: ComposerUsageScope?) {
        guard scope != key else { return }
        resetForConnectionChange()
        scope = key
    }

    mutating func begin(_ key: ComposerUsageScope) -> Request {
        transition(to: key)
        let request = Request(scope: key)
        pending = request
        return request
    }

    mutating func finish(_ request: Request, usage: ComposerUsage?) {
        guard pending == request else { return }
        pending = nil
        if let usage {
            reading = Reading(usage: usage)
        } else {
            reading?.stale = true
        }
    }

    mutating func resetForConnectionChange() {
        scope = nil
        pending = nil
        reading = nil
    }
}

@MainActor
@Observable
final class ComposerCompactionActionController {
    var isMutating = false
    var errorMessage: String?
    var noticeMessage: String?
    private var activeScope: ComposerUsageScope?
    private var mutationGeneration: UInt64 = 0
    private var awaitingExternalCompactScope: ComposerUsageScope?

    func resetForConnectionChange(scope: ComposerUsageScope?) {
        guard activeScope != scope else { return }
        activeScope = scope
        mutationGeneration &+= 1
        isMutating = false
        errorMessage = nil
        noticeMessage = nil
        awaitingExternalCompactScope = nil
    }

    func updatePolicy(
        scope: ComposerUsageScope,
        mode: SessionCompactionUpdateMode,
        thresholdPercent: Int?,
        canMutate: Bool,
        disabledReason: String?,
        repository: (any SessionCompactionPolicyRepository)?
    ) async -> Bool {
        guard !isMutating else { return false }
        guard canMutate else {
            errorMessage = disabledReason ?? "보기 전용 연결에서는 압축 정책을 바꿀 수 없습니다."
            return false
        }
        guard let repository else {
            errorMessage = "압축 정책을 저장할 수 있는 연결이 없습니다."
            return false
        }
        activeScope = scope
        mutationGeneration &+= 1
        let gen = mutationGeneration
        isMutating = true
        errorMessage = nil
        noticeMessage = nil
        defer {
            if mutationGeneration == gen {
                isMutating = false
            }
        }
        do {
            try await repository.updateCompactionPolicy(
                for: scope,
                mode: mode,
                thresholdPercent: thresholdPercent
            )
            guard mutationGeneration == gen, activeScope == scope else { return false }
            switch mode {
            case .custom:
                noticeMessage = "이 세션의 자동 압축 임계값을 \(thresholdPercent ?? 0)%로 저장했습니다."
            case .provider:
                noticeMessage = "이 세션의 자동 압축을 제공자 기본 정책에 위임했습니다."
            case .inherit:
                noticeMessage = "세션 개별 압축 설정을 해제하고 전역·기본 정책을 상속합니다."
            }
            return true
        } catch {
            guard mutationGeneration == gen, activeScope == scope else { return false }
            errorMessage = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }

    @discardableResult
    func beginReducerCompact(
        scope: ComposerUsageScope,
        canMutate: Bool,
        busy: Bool,
        disabledReason: String?,
        handler: (ComposerUsageScope) -> Bool
    ) -> Bool {
        guard !isMutating else { return false }
        guard canMutate else {
            errorMessage = disabledReason ?? "보기 전용 연결에서는 문맥 압축을 실행할 수 없습니다."
            return false
        }
        guard !busy else {
            errorMessage = "답변이 진행 중일 때는 문맥 압축을 실행할 수 없습니다."
            return false
        }
        activeScope = scope
        mutationGeneration &+= 1
        errorMessage = nil
        noticeMessage = nil
        awaitingExternalCompactScope = nil
        guard handler(scope) else {
            errorMessage = "현재 상태에서는 문맥 압축을 실행할 수 없습니다."
            return false
        }
        awaitingExternalCompactScope = scope
        return true
    }

    func handleCompactionPhaseChange(
        _ nextPhase: SessionCompactionPhase?,
        scope: ComposerUsageScope
    ) -> Bool {
        guard awaitingExternalCompactScope == scope, activeScope == scope else {
            return false
        }
        switch nextPhase {
        case .busy:
            return false
        case .done:
            awaitingExternalCompactScope = nil
            errorMessage = nil
            noticeMessage = "문맥 압축을 요청했습니다. 다음 턴부터 압축된 문맥을 사용합니다."
            return true
        case .failed(let message):
            awaitingExternalCompactScope = nil
            noticeMessage = nil
            let trimmed = message?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            errorMessage = trimmed.isEmpty ? "문맥 압축에 실패했습니다." : trimmed
            return false
        case .interrupted(let message):
            awaitingExternalCompactScope = nil
            noticeMessage = nil
            let trimmed = message?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
            errorMessage = trimmed.isEmpty ? "대화 압축이 중단됐어요." : trimmed
            return false
        case .idle, .none:
            awaitingExternalCompactScope = nil
            return false
        }
    }

    func compactNow(
        scope: ComposerUsageScope,
        canMutate: Bool,
        busy: Bool,
        disabledReason: String?,
        repository: (any SessionCompactionPolicyRepository)?
    ) async -> Bool {
        guard !isMutating else { return false }
        guard canMutate else {
            errorMessage = disabledReason ?? "보기 전용 연결에서는 문맥 압축을 실행할 수 없습니다."
            return false
        }
        guard !busy else {
            errorMessage = "답변이 진행 중일 때는 문맥 압축을 실행할 수 없습니다."
            return false
        }
        guard let repository else {
            errorMessage = "문맥 압축을 실행할 수 있는 연결이 없습니다."
            return false
        }
        activeScope = scope
        mutationGeneration &+= 1
        let gen = mutationGeneration
        isMutating = true
        errorMessage = nil
        noticeMessage = nil
        defer {
            if mutationGeneration == gen {
                isMutating = false
            }
        }
        do {
            try await repository.compactSessionNow(for: scope)
            guard mutationGeneration == gen, activeScope == scope else { return false }
            noticeMessage = "문맥 압축을 요청했습니다. 다음 턴부터 압축된 문맥을 사용합니다."
            return true
        } catch {
            guard mutationGeneration == gen, activeScope == scope else { return false }
            errorMessage = BotDashboardMemoryPolicy.userFacingError(error)
            return false
        }
    }
}
