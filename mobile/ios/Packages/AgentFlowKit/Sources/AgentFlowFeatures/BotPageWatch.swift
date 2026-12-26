import AgentFlowData
import AgentFlowDomain
import SwiftUI

struct BotPageWatch: ViewModifier {
    private struct ExpiryKey: Equatable {
        let deadline: BotPageDeadline?
        let isActive: Bool
    }

    private static let closingCodes: Set<String> = [
        "page_revoked", "page_expired", "page_not_found", "bot_not_found", "not_found", "forbidden", "mobile_scope_denied",
    ]

    let pageId: String
    let viewModel: BotDashboardMemoryViewModel
    let client: (any BotDashboardMemoryClientProtocol)?
    let onUnauthorized: (@MainActor () -> Void)?

    @Environment(\.scenePhase) private var scenePhase
    @State private var returns = 0

    private var isActive: Bool { scenePhase == .active }

    private var shown: BotPageBundleResponse? {
        viewModel.selectedPageBundle?.page.pageId == pageId ? viewModel.selectedPageBundle : nil
    }

    static func requiresLatestCheck(_ error: Error) -> Bool {
        if case DomainError.serverRefused(let code, _) = error {
            return code.lowercased() == "page_expired"
        }
        return false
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
            .task(id: isActive && shown != nil) { await listen() }
            .task(id: ExpiryKey(deadline: shown?.deadline, isActive: isActive)) { await expire() }
            .task(id: returns) { if returns > 0 { await recheck() } }
            .onChange(of: scenePhase) { _, phase in
                closeIfExpired()
                if phase == .active { returns &+= 1 }
            }
    }

    private func hide(code: String) {
        let refusal = DomainError.serverRefused(code: code, message: "")
        viewModel.hidePageBundle(pageId: pageId, reason: BotDashboardMemoryPolicy.userFacingError(refusal))
    }

    private func closeIfExpired() {
        if let left = shown?.deadline?.remaining(), left <= .zero { hide(code: "page_expired") }
    }

    private func expire() async {
        while isActive, !Task.isCancelled, let deadline = shown?.deadline {
            let left = deadline.remaining()
            if left <= .zero { return hide(code: "page_expired") }
            try? await Task.sleep(for: min(left, BotPageDeadline.recheckInterval))
        }
    }

    private func listen() async {
        guard isActive, shown != nil, let source = client as? any BotPageSignalSource else { return }
        var recheckTask: Task<Void, Never>?
        defer { recheckTask?.cancel() }
        for await signal in source.pageSignals() {
            if Task.isCancelled { break }
            switch signal {
            case .reconnected:
                recheckTask?.cancel()
                recheckTask = Task { @MainActor in await recheck() }
            case .changed(let botId, let changed, let revoked):
                guard changed == pageId, botId == shown?.page.botId else { continue }
                if revoked {
                    recheckTask?.cancel()
                    recheckTask = nil
                    hide(code: "page_revoked")
                } else {
                    recheckTask?.cancel()
                    recheckTask = Task { @MainActor in await recheck() }
                }
            }
        }
    }

    private func recheck() async {
        guard let client else { return }
        await viewModel.recheckPageBundle(pageId: pageId, onUnauthorized: onUnauthorized) { botId in
            try await client.fetchPageBundle(botId: botId, pageId: pageId)
        }
    }
}

extension BotDashboardMemoryViewModel {
    func recheckPageBundle(
        pageId: String,
        onUnauthorized: (@MainActor () -> Void)?,
        fetch: @MainActor (String) async throws -> BotPageBundleResponse
    ) async {
        guard let current = selectedPageBundle, current.page.pageId == pageId else { return }
        let check = beginPageCheck()
        do {
            let latest = try await fetch(current.page.botId)
            guard !Task.isCancelled else { return }
            refreshPageBundle(latest, for: check)
        } catch {
            let validCheck = BotPageWatch.requiresLatestCheck(error) ? isLatestCheck(check) : isSameOpening(check)
            guard !Task.isCancelled, BotPageWatch.closesOpenPage(error), validCheck,
                  selectedPageBundle?.page.pageId == pageId else { return }
            if case DomainError.unauthorized = error { onUnauthorized?() }
            hidePageBundle(pageId: pageId, reason: BotDashboardMemoryPolicy.userFacingError(error))
        }
    }
}
