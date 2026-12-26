import AgentFlowDomain
import Foundation

@MainActor
func makeEvidenceStore(
    repository: any EvidenceRepository,
    currentHost: @escaping @MainActor () -> String? = { "default" },
    pullRequests: @escaping @MainActor () -> [RunPullRequest]
) -> EvidenceStore {
    EvidenceStore(initialState: EvidenceState(), reducer: EvidenceReducer()) { effect, send in
        let dispatch = HostScope(currentHost).limit(send)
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
                    dispatch(.loadFailed(UserFacingCopy.errorMessageKo(error), generation: generation))
                }
            case .runAction(let project, let run, let action, let answer):
                do {
                    let result = try await repository.performAction(project: project, run: run, action: action, answer: answer)
                    dispatch(.performed(run: run, result))
                } catch {
                    dispatch(.performFailed(
                        run: run,
                        message: UserFacingCopy.errorMessageKo(error),
                        awaitsChange: RunActionGate.awaitsChange(after: error),
                        isOutcomeUnknown: RunActionGate.isOutcomeUnknown(after: error)
                    ))
                }
            }
        }
    }
}
