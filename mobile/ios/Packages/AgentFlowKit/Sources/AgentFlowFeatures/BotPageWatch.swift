import AgentFlowData
import AgentFlowDomain
import SwiftUI

struct BotPageWatch: ViewModifier {
    private struct ExpiryKey: Equatable {
        let deadline: BotPageDeadline?
        let phase: ScenePhase
    }

    private static let closingCodes: Set<String> = [
        "page_revoked", "page_expired", "page_not_found", "bot_not_found", "not_found", "forbidden", "mobile_scope_denied",
    ]

    let pageId: String
    let viewModel: BotDashboardMemoryViewModel
    let client: (any BotDashboardMemoryClientProtocol)?
    let onUnauthorized: (@MainActor () -> Void)?

    @Environment(\.scenePhase) private var scenePhase

    private var shown: BotPageBundleResponse? {
        viewModel.selectedPageBundle?.page.pageId == pageId ? viewModel.selectedPageBundle : nil
    }

    static func closesOpenPage(_ error: Error) -> Bool {
        switch error {
        case DomainError.unauthorized: true
        case DomainError.serverRefused(let code, _): closingCodes.contains(code.lowercased())
        default: false
        }
    }

    func body(content: Content) -> some View {
        content
            .task(id: shown != nil) { await listen() }
            .task(id: ExpiryKey(deadline: shown?.deadline, phase: scenePhase)) { await expire() }
            .onChange(of: scenePhase) { _, phase in
                if phase == .active { Task { await recheck() } }
            }
    }

    private func hide(code: String) {
        let refusal = DomainError.serverRefused(code: code, message: "")
        viewModel.hidePageBundle(pageId: pageId, reason: BotDashboardMemoryPolicy.userFacingError(refusal))
    }

    private func expire() async {
        while !Task.isCancelled, let deadline = shown?.deadline {
            let left = deadline.remaining()
            if left <= .zero { return hide(code: "page_expired") }
            try? await Task.sleep(for: min(left, BotPageDeadline.recheckInterval))
        }
    }

    private func listen() async {
        guard shown != nil, let source = client as? any BotPageSignalSource else { return }
        for await signal in source.pageSignals() {
            switch signal {
            case .reconnected:
                await recheck()
            case .changed(let changed, let revoked):
                guard changed == pageId else { continue }
                if revoked { hide(code: "page_revoked") } else { await recheck() }
            }
        }
    }

    private func recheck() async {
        guard let client, let current = shown else { return }
        do {
            let latest = try await client.fetchPageBundle(botId: current.page.botId, pageId: pageId)
            viewModel.refreshPageBundle(latest)
        } catch {
            guard Self.closesOpenPage(error), shown != nil else { return }
            if case DomainError.unauthorized = error { onUnauthorized?() }
            viewModel.hidePageBundle(pageId: pageId, reason: BotDashboardMemoryPolicy.userFacingError(error))
        }
    }
}
