import Foundation

public struct HealthStudioState: Sendable, Equatable {
    public var activeTab: HealthStudioTab
    public var windowDays: HealthWindowDays
    public var botFilter: BotHealthFilter
    public var sessionScope: MobileScope?

    public var healthRequestGeneration: UInt64
    public var reproRequestGeneration: UInt64
    public var reproCreateGeneration: UInt64
    public var hillClimbRequestGeneration: UInt64

    public var isLoadingHealth: Bool
    public var isLoadingRepro: Bool
    public var isLoadingHillClimb: Bool
    public var isSubmittingReproPlan: Bool

    public var healthSummary: BotSkillHealthSummary?
    public var reproRuns: OncallReproRunsSnapshot?
    public var hillClimbRuns: HillClimbRunsSnapshot?
    public var selectedPlanId: String?
    public var lastCreatedPlanId: String?

    public var healthError: String?
    public var reproError: String?
    public var reproCapabilityUnavailable: Bool
    public var reproCreateError: String?
    public var reproCreateReadonlyBlocked: Bool
    public var hillClimbError: String?

    public init(
        activeTab: HealthStudioTab = .botHealth,
        windowDays: HealthWindowDays = .seven,
        botFilter: BotHealthFilter = .all,
        sessionScope: MobileScope? = nil,
        healthRequestGeneration: UInt64 = 0,
        reproRequestGeneration: UInt64 = 0,
        reproCreateGeneration: UInt64 = 0,
        hillClimbRequestGeneration: UInt64 = 0,
        isLoadingHealth: Bool = false,
        isLoadingRepro: Bool = false,
        isLoadingHillClimb: Bool = false,
        isSubmittingReproPlan: Bool = false,
        healthSummary: BotSkillHealthSummary? = nil,
        reproRuns: OncallReproRunsSnapshot? = nil,
        hillClimbRuns: HillClimbRunsSnapshot? = nil,
        selectedPlanId: String? = nil,
        lastCreatedPlanId: String? = nil,
        healthError: String? = nil,
        reproError: String? = nil,
        reproCapabilityUnavailable: Bool = false,
        reproCreateError: String? = nil,
        reproCreateReadonlyBlocked: Bool = false,
        hillClimbError: String? = nil
    ) {
        self.activeTab = activeTab
        self.windowDays = windowDays
        self.botFilter = botFilter
        self.sessionScope = sessionScope
        self.healthRequestGeneration = healthRequestGeneration
        self.reproRequestGeneration = reproRequestGeneration
        self.reproCreateGeneration = reproCreateGeneration
        self.hillClimbRequestGeneration = hillClimbRequestGeneration
        self.isLoadingHealth = isLoadingHealth
        self.isLoadingRepro = isLoadingRepro
        self.isLoadingHillClimb = isLoadingHillClimb
        self.isSubmittingReproPlan = isSubmittingReproPlan
        self.healthSummary = healthSummary
        self.reproRuns = reproRuns
        self.hillClimbRuns = hillClimbRuns
        self.selectedPlanId = selectedPlanId
        self.lastCreatedPlanId = lastCreatedPlanId
        self.healthError = healthError
        self.reproError = reproError
        self.reproCapabilityUnavailable = reproCapabilityUnavailable
        self.reproCreateError = reproCreateError
        self.reproCreateReadonlyBlocked = reproCreateReadonlyBlocked
        self.hillClimbError = hillClimbError
    }

    public var isReadonlySession: Bool {
        sessionScope == .readonly
    }

    public var canCreateReproPlan: Bool {
        sessionScope == .standard && !reproCapabilityUnavailable && !reproCreateReadonlyBlocked
    }

    public var isRefreshingAny: Bool {
        isLoadingHealth || isLoadingRepro || isLoadingHillClimb
    }

    public var filteredBots: [BotHealthEntry] {
        guard let summary = healthSummary else { return [] }
        return summary.bots.filter { botFilter.matches($0.healthStatus) }
    }

    public var selectedReproPlan: OncallReproPlan? {
        guard let runs = reproRuns?.runs, !runs.isEmpty else { return nil }
        if let selectedPlanId, let match = runs.first(where: { $0.planId == selectedPlanId }) {
            return match
        }
        return runs.first
    }
}

public enum HealthStudioIntent: Sendable, Equatable {
    case updateScope(MobileScope?)
    case selectTab(HealthStudioTab)
    case selectWindow(HealthWindowDays)
    case selectBotFilter(BotHealthFilter)
    case selectReproPlan(String?)
    case loadAll
    case loadHealth
    case loadReproRuns
    case loadHillClimbRuns
    case healthLoaded(BotSkillHealthSummary, generation: UInt64)
    case healthFailed(code: String?, message: String, generation: UInt64)
    case reproRunsLoaded(OncallReproRunsSnapshot, generation: UInt64)
    case reproRunsFailed(code: String?, message: String, generation: UInt64)
    case hillClimbLoaded(HillClimbRunsSnapshot, generation: UInt64)
    case hillClimbFailed(code: String?, message: String, generation: UInt64)
    case submitReproPlan(CreateOncallReproPlanInput)
    case reproPlanCreated(OncallReproPlan, generation: UInt64)
    case reproPlanCreateFailed(code: String?, message: String, generation: UInt64)
    case clearReproCreateFeedback
    case resetForConnectionChange
}

public enum HealthStudioEffect: Sendable, Equatable {
    case fetchHealthSummary(days: Int, generation: UInt64)
    case fetchReproRuns(limit: Int, generation: UInt64)
    case createReproPlan(CreateOncallReproPlanInput, generation: UInt64)
    case fetchHillClimbRuns(limit: Int, generation: UInt64)
}

public struct HealthStudioReducer: MviReducer {
    public init() {}

    public func reduce(
        state: HealthStudioState,
        intent: HealthStudioIntent
    ) -> ReduceResult<HealthStudioState, HealthStudioEffect> {
        var next = state
        switch intent {
        case .updateScope(let scope):
            next.sessionScope = scope
            if scope != .readonly {
                next.reproCreateReadonlyBlocked = false
            }
            return ReduceResult(state: next)

        case .selectTab(let tab):
            next.activeTab = tab
            return ReduceResult(state: next)

        case .selectWindow(let window):
            next.windowDays = window
            next.healthRequestGeneration &+= 1
            next.isLoadingHealth = true
            next.healthError = nil
            return ReduceResult(
                state: next,
                effects: [.fetchHealthSummary(days: window.rawValue, generation: next.healthRequestGeneration)]
            )

        case .selectBotFilter(let filter):
            next.botFilter = filter
            return ReduceResult(state: next)

        case .selectReproPlan(let planId):
            next.selectedPlanId = planId
            return ReduceResult(state: next)

        case .loadAll:
            next.healthRequestGeneration &+= 1
            next.reproRequestGeneration &+= 1
            next.hillClimbRequestGeneration &+= 1
            next.isLoadingHealth = true
            next.isLoadingRepro = true
            next.isLoadingHillClimb = true
            next.healthError = nil
            next.reproError = nil
            next.reproCreateError = nil
            next.hillClimbError = nil
            return ReduceResult(
                state: next,
                effects: [
                    .fetchHealthSummary(days: next.windowDays.rawValue, generation: next.healthRequestGeneration),
                    .fetchReproRuns(limit: HealthStudioConstants.defaultListLimit, generation: next.reproRequestGeneration),
                    .fetchHillClimbRuns(limit: HealthStudioConstants.defaultListLimit, generation: next.hillClimbRequestGeneration)
                ]
            )

        case .loadHealth:
            next.healthRequestGeneration &+= 1
            next.isLoadingHealth = true
            next.healthError = nil
            return ReduceResult(
                state: next,
                effects: [.fetchHealthSummary(days: next.windowDays.rawValue, generation: next.healthRequestGeneration)]
            )

        case .loadReproRuns:
            next.reproRequestGeneration &+= 1
            next.isLoadingRepro = true
            next.reproError = nil
            return ReduceResult(
                state: next,
                effects: [.fetchReproRuns(limit: HealthStudioConstants.defaultListLimit, generation: next.reproRequestGeneration)]
            )

        case .loadHillClimbRuns:
            next.hillClimbRequestGeneration &+= 1
            next.isLoadingHillClimb = true
            next.hillClimbError = nil
            return ReduceResult(
                state: next,
                effects: [.fetchHillClimbRuns(limit: HealthStudioConstants.defaultListLimit, generation: next.hillClimbRequestGeneration)]
            )

        case .healthLoaded(let summary, let generation):
            guard generation == state.healthRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingHealth = false
            next.healthSummary = summary
            next.healthError = nil
            return ReduceResult(state: next)

        case .healthFailed(let code, let message, let generation):
            guard generation == state.healthRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingHealth = false
            next.healthError = HealthStudioFormat.translateErrorKo(
                code: code,
                fallback: message,
                context: .healthSummary
            )
            return ReduceResult(state: next)

        case .reproRunsLoaded(let snapshot, let generation):
            guard generation == state.reproRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingRepro = false
            next.reproCapabilityUnavailable = false
            next.reproRuns = snapshot
            next.reproError = nil
            if let currentId = next.selectedPlanId,
               !snapshot.runs.contains(where: { $0.planId == currentId }) {
                next.selectedPlanId = snapshot.runs.first?.planId
            } else if next.selectedPlanId == nil {
                next.selectedPlanId = snapshot.runs.first?.planId
            }
            return ReduceResult(state: next)

        case .reproRunsFailed(let code, let message, let generation):
            guard generation == state.reproRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingRepro = false
            if code == "capability_unavailable" {
                next.reproCapabilityUnavailable = true
                next.reproRuns = nil
            }
            next.reproError = HealthStudioFormat.translateErrorKo(
                code: code,
                fallback: message,
                context: .reproRuns
            )
            return ReduceResult(state: next)

        case .hillClimbLoaded(let snapshot, let generation):
            guard generation == state.hillClimbRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingHillClimb = false
            next.hillClimbRuns = snapshot
            next.hillClimbError = nil
            return ReduceResult(state: next)

        case .hillClimbFailed(let code, let message, let generation):
            guard generation == state.hillClimbRequestGeneration else {
                return ReduceResult(state: state)
            }
            next.isLoadingHillClimb = false
            next.hillClimbError = HealthStudioFormat.translateErrorKo(
                code: code,
                fallback: message,
                context: .hillClimb
            )
            return ReduceResult(state: next)

        case .submitReproPlan(let draft):
            guard !next.isSubmittingReproPlan else {
                return ReduceResult(state: next)
            }
            if next.reproCapabilityUnavailable {
                next.reproCreateError = HealthStudioFormat.translateErrorKo(
                    code: "capability_unavailable",
                    fallback: "",
                    context: .createReproPlan
                )
                return ReduceResult(state: next)
            }
            guard next.sessionScope == .standard, !next.reproCreateReadonlyBlocked else {
                if next.sessionScope == .readonly || next.reproCreateReadonlyBlocked {
                    next.reproCreateReadonlyBlocked = true
                    next.reproCreateError = HealthStudioFormat.translateErrorKo(
                        code: "mobile_readonly",
                        fallback: "",
                        context: .createReproPlan
                    )
                } else {
                    next.reproCreateError = "세션 권한을 확인하는 중입니다. 잠시 후 다시 시도해 주세요."
                }
                return ReduceResult(state: next)
            }
            switch ReproPlanDraftValidation.validate(draft) {
            case .failure(let validationError):
                next.reproCreateError = validationError.messageKo
                return ReduceResult(state: next)
            case .success(let validated):
                next.reproCreateGeneration &+= 1
                next.isSubmittingReproPlan = true
                next.reproCreateError = nil
                next.reproCreateReadonlyBlocked = false
                next.lastCreatedPlanId = nil
                return ReduceResult(
                    state: next,
                    effects: [.createReproPlan(validated, generation: next.reproCreateGeneration)]
                )
            }

        case .reproPlanCreated(let plan, let generation):
            guard generation == state.reproCreateGeneration else {
                return ReduceResult(state: state)
            }
            next.isSubmittingReproPlan = false
            next.reproCapabilityUnavailable = false
            next.reproCreateError = nil
            next.reproCreateReadonlyBlocked = false
            next.selectedPlanId = plan.planId
            next.lastCreatedPlanId = plan.planId
            if let existing = next.reproRuns {
                next.reproRuns = existing.upserting(plan)
            } else {
                next.reproRuns = OncallReproRunsSnapshot(
                    schemaVersion: plan.schemaVersion,
                    generatedAt: plan.updatedAt,
                    total: 1,
                    awaitingApproval: plan.approvalStatus == .awaitingOwnerApproval ? 1 : 0,
                    approved: plan.approvalStatus == .approvedForSandbox ? 1 : 0,
                    rejected: plan.approvalStatus == .rejected ? 1 : 0,
                    runs: [plan]
                )
            }
            next.reproRequestGeneration &+= 1
            next.isLoadingRepro = true
            return ReduceResult(
                state: next,
                effects: [.fetchReproRuns(limit: HealthStudioConstants.defaultListLimit, generation: next.reproRequestGeneration)]
            )

        case .reproPlanCreateFailed(let code, let message, let generation):
            guard generation == state.reproCreateGeneration else {
                return ReduceResult(state: state)
            }
            next.isSubmittingReproPlan = false
            if code == "capability_unavailable" {
                next.reproCapabilityUnavailable = true
            }
            if Self.isReadonlyRefusal(code) {
                next.reproCreateReadonlyBlocked = true
            }
            next.reproCreateError = HealthStudioFormat.translateErrorKo(
                code: code,
                fallback: message,
                context: .createReproPlan
            )
            return ReduceResult(state: next)

        case .clearReproCreateFeedback:
            next.reproCreateError = nil
            next.lastCreatedPlanId = nil
            return ReduceResult(state: next)

        case .resetForConnectionChange:
            next.healthRequestGeneration &+= 1
            next.reproRequestGeneration &+= 1
            next.reproCreateGeneration &+= 1
            next.hillClimbRequestGeneration &+= 1
            next.isLoadingHealth = false
            next.isLoadingRepro = false
            next.isLoadingHillClimb = false
            next.isSubmittingReproPlan = false
            next.healthSummary = nil
            next.reproRuns = nil
            next.hillClimbRuns = nil
            next.selectedPlanId = nil
            next.lastCreatedPlanId = nil
            next.healthError = nil
            next.reproError = nil
            next.reproCapabilityUnavailable = false
            next.reproCreateError = nil
            next.reproCreateReadonlyBlocked = false
            next.hillClimbError = nil
            return ReduceResult(state: next)
        }
    }

    private static func isReadonlyRefusal(_ code: String?) -> Bool {
        guard let code else { return false }
        return code == "mobile_readonly"
            || code == "mobile_scope_denied"
            || code == "mobile_forbidden"
            || code == "forbidden"
            || code == "http_403"
    }
}
