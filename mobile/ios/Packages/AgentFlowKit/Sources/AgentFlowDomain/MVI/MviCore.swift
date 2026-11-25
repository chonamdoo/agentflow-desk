import Foundation

public struct ReduceResult<State: Sendable & Equatable, Effect: Sendable & Equatable>: Sendable, Equatable {
    public let state: State
    public let effects: [Effect]

    public init(state: State, effects: [Effect] = []) {
        self.state = state
        self.effects = effects
    }
}

public protocol MviReducer: Sendable {
    associatedtype State: Sendable & Equatable
    associatedtype Intent: Sendable & Equatable
    associatedtype Effect: Sendable & Equatable

    func reduce(state: State, intent: Intent) -> ReduceResult<State, Effect>
}
