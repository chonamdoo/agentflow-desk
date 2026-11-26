import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI

@main
struct AgentFlowApp: App {
    @State private var router = AppRouter()
    @State private var stores = AppStores()

    var body: some Scene {
        WindowGroup {
            RootView(router: router, stores: stores)
                .onOpenURL { url in
                    router.handleDeepLink(url)
                    if let pending = router.pendingDeepLinkURI {
                        stores.connection.send(.receiveDeepLinkURI(pending))
                        stores.connection.send(.confirmPendingPairing)
                        router.pendingDeepLinkURI = nil
                    }
                }
        }
    }
}
