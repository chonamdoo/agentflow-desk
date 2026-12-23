import AgentFlowDomain
import SwiftUI

struct FollowMovedSession: ViewModifier {
    let store: ProjectSessionStore
    let sessionId: String
    let open: ((String) -> Void)?

    func body(content: Content) -> some View {
        content.onChange(of: store.state.movedSession) { _, moved in
            guard let moved, moved.from == sessionId else { return }
            open?(moved.to)
        }
    }
}

extension ProjectSessionView {
    func followingMovedSession(_ open: @escaping (String) -> Void) -> ProjectSessionView {
        var view = self
        view.openMovedSession = open
        return view
    }
}
