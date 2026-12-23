import AgentFlowDomain
import Foundation

@MainActor
func makeEvidenceStore(
    repository: any EvidenceRepository,
    currentHost: (@MainActor () -> String?)? = nil,
    message: @escaping @MainActor (Error) -> String = { $0.localizedDescription },
    pullRequests: @escaping @MainActor () -> [RunPullRequest]
) -> EvidenceStore {
    EvidenceStore(initialState: EvidenceState(), reducer: EvidenceReducer()) { effect, send in
        let dispatch: @MainActor (EvidenceIntent) -> Void
        if let currentHost { dispatch = HostScope(currentHost).limit(send) } else { dispatch = send }
        Task {
            switch effect {
            case .fetchEvidence(let project, let run, let state, let title, let generation, let delaySeconds):
                do {
                    try await Task.sleep(for: .seconds(delaySeconds))
                    let evidence = try await repository.fetchEvidence(
                        project: project, run: run, state: state, title: title, pullRequests: pullRequests()
                    )
                    dispatch(.loaded(evidence, generation: generation))
                } catch {
                    dispatch(.loadFailed(message(error), generation: generation))
                }
            case .runAction(let project, let run, let action, let answer):
                do {
                    let result = try await repository.performAction(project: project, run: run, action: action, answer: answer)
                    dispatch(.performed(run: run, result))
                } catch {
                    dispatch(.performFailed(
                        run: run, message: message(error), awaitsChange: RunActionGate.awaitsChange(after: error)
                    ))
                }
            }
        }
    }
}
