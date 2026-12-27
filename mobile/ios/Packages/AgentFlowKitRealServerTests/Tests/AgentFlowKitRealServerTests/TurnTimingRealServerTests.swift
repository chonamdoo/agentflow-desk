#if os(macOS)
@testable import AgentFlowFeatures
import Foundation
import XCTest

extension ServerMetaRealServerTests {
    func testTheSessionScreenGetsTheTurnClockFromTheServer() async throws {
        let script = """
        #!/bin/sh
        case "${1:-}" in --version|-v) echo '9.9.9'; exit 0 ;; esac
        printf '%s\\n' '{"type":"thread.started","thread_id":"clock-th"}'
        sleep 20
        """
        try await LiveDesk.run(providerScript: script) { desk in
            let project = try await makeProject(desk)
            let repository = try await desk.pair(.standard).repository()
            let held = try await makeSession(desk, project: project, text: "오래 걸리는 일")
            try await desk.wait("turn clock") {
                let json = try await repository.fetchSessionDetail(sessionId: held).supplements?.turnTimingJson
                return SessionSupplementRenderer().turnTimingLine(json: json, now: Date(), isIsolated: false)?
                    .hasPrefix("이번 답") == true
            }
        }
    }
}
#endif
