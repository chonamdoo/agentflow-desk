import AgentFlowDomain
import SwiftUI

struct ResetCountdown<Content: View>: View {
    let reset: Date?
    let content: (String?, Date) -> Content

    init(_ reset: Date?, @ViewBuilder content: @escaping (String?, Date) -> Content) {
        self.reset = reset
        self.content = content
    }

    var body: some View {
        TimelineView(.everyMinute) { _ in
            let now = Date()
            content(reset.map { DurationCopy.untilReset($0, now: now) }, now)
        }
    }
}
