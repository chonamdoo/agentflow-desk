import AgentFlowDomain
import Foundation

@MainActor
func makeEvidenceStore(
    repository: any EvidenceRepository,
    pullRequests: @escaping @MainActor () -> [RunPullRequest]
) -> EvidenceStore {
    EvidenceStore(initialState: EvidenceState(), reducer: EvidenceReducer()) { effect, dispatch in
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
                    dispatch(.loadFailed(error.localizedDescription, generation: generation))
                }
            case .runAction(let project, let run, let action, let answer):
                do {
                    let result = try await repository.performAction(project: project, run: run, action: action, answer: answer)
                    dispatch(.performed(run: run, result))
                } catch {
                    dispatch(.performFailed(
                        run: run, message: error.localizedDescription, awaitsChange: RunActionGate.awaitsChange(after: error)
                    ))
                }
            }
        }
    }
}
