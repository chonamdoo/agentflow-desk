import AgentFlowDomain
import Foundation
import Observation

@MainActor
@Observable
public final class MviStore<State: Sendable & Equatable, Intent: Sendable & Equatable, Effect: Sendable & Equatable> {
    public private(set) var state: State

    private let reduceFn: @Sendable (State, Intent) -> ReduceResult<State, Effect>
    private let effectHandler: @MainActor (Effect, @escaping @MainActor (Intent) -> Void) -> Void
    @ObservationIgnored var onReduced: (@MainActor (Intent, State) -> Void)?

    public init<R: MviReducer>(
        initialState: State,
        reducer: R,
        effectHandler: @escaping @MainActor (Effect, @escaping @MainActor (Intent) -> Void) -> Void
    ) where R.State == State, R.Intent == Intent, R.Effect == Effect {
        self.state = initialState
        self.reduceFn = { state, intent in reducer.reduce(state: state, intent: intent) }
        self.effectHandler = effectHandler
    }

    public func send(_ intent: Intent) {
        let previous = state
        let result = reduceFn(previous, intent)
        state = result.state
        onReduced?(intent, previous)
        for effect in result.effects {
            effectHandler(effect) { [weak self] followUp in
                self?.send(followUp)
            }
        }
    }
}
