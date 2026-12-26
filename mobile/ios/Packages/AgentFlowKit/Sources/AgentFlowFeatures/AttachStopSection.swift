import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import SwiftUI

struct AttachStopRequest: Equatable {
    let scope: DirectoryScope
    let projectID: String
    let active: Bool
    let reloading: Bool

    var canRead: Bool { active && !reloading && scope.profile != nil }
}

struct AttachStopState {
    private var current: AttachStopRequest?
    private var stops: [AttachStop] = []
    private var failed = false
    private var loaded = false

    mutating func begin(_ request: AttachStopRequest) {
        if current?.scope != request.scope || current?.projectID != request.projectID {
            stops = []
            failed = false
            loaded = false
        }
        current = request
    }

    mutating func finish(_ result: [AttachStop]?, for request: AttachStopRequest) {
        guard current == request else { return }
        stops = result ?? []
        failed = result == nil
        loaded = result != nil
    }

    func visible(projectID: String, scope: DirectoryScope) -> [AttachStop] {
        guard current?.projectID == projectID, current?.scope == scope else { return [] }
        return stops
    }

    func hasNone(projectID: String, scope: DirectoryScope) -> Bool {
        current?.projectID == projectID && current?.scope == scope && loaded && stops.isEmpty
    }

    func hasFailed(projectID: String, scope: DirectoryScope) -> Bool {
        current?.projectID == projectID && current?.scope == scope && failed
    }
}

enum AttachStopReader {
    static func read(
        _ request: AttachStopRequest,
        client: WorkspaceClient?
    ) async -> (stops: [AttachStop]?, unauthorized: Bool) {
        guard let client else { return (nil, false) }
        do {
            return (try await client.attachStops(projectId: request.projectID), false)
        } catch {
            if case DomainError.unauthorized = error { return (nil, true) }
            return (nil, false)
        }
    }
}

struct AttachStopLoader: ViewModifier {
    let request: AttachStopRequest
    let connection: ConnectionStore
    @Binding var state: AttachStopState

    func body(content: Content) -> some View {
        content.task(id: request) {
            state.begin(request)
            guard request.canRead, request.scope == DirectoryScope(connection.state) else { return }
            let result = await AttachStopReader.read(request, client: connection.state.workspace)
            guard !Task.isCancelled, request.scope == DirectoryScope(connection.state) else { return }
            state.finish(result.stops, for: request)
            if result.unauthorized { connection.send(.sessionUnauthorized) }
        }
    }
}

struct AttachStopSection: View {
    let stops: [AttachStop]
    let failed: Bool

    var body: some View {
        if failed {
            NaraNote(
                message: "멈춘 까닭을 불러오지 못했어요",
                reason: "아래로 당겨 다시 불러와 주세요.",
                tone: .failed
            )
        }
        if !stops.isEmpty {
            SectionHeading(text: "멈춘 작업")
            ForEach(stops) { stop in
                NaraNote(
                    message: stop.title,
                    reason: "\(stop.reasonText())\n다음에 할 일: \(stop.nextStepText)",
                    tone: .neutral
                )
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("attach-stop-\(stop.cardKey)")
            }
        }
    }
}
