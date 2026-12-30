import AgentFlowData
import AgentFlowDesignSystem
import AgentFlowDomain
import AgentFlowFeatures
import SwiftUI
import UIKit

/// Receives the APNs device token iOS issues after notification permission is granted.
final class PushAppDelegate: NSObject, UIApplicationDelegate {
    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken deviceToken: Data) {
        PushTokenCenter.shared.update(deviceToken: deviceToken)
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        PushTokenCenter.shared.fail(error.localizedDescription)
    }
}

@main
struct AgentFlowApp: App {
    @UIApplicationDelegateAdaptor(PushAppDelegate.self) private var appDelegate
    @State private var router = AppRouter()
    @State private var stores = AppStores()

    var body: some Scene {
        WindowGroup {
            RootView(router: router, stores: stores)
                .onOpenURL { url in
                    if let anchor = QaPushNotificationPayload.parseDeepLink(url) {
                        stores.qa.send(.selectRequest(requestId: anchor.requestId, afRun: anchor.afRun, platform: anchor.platform, attempt: anchor.attempt))
                        router.openQaAnchor(anchor)
                        return
                    }
                    router.handleDeepLink(url, currentPairingStage: stores.connection.state.stage)
                    if let pending = router.pendingDeepLinkURI {
                        stores.connection.send(.receiveDeepLinkURI(pending))
                        stores.connection.send(.confirmPendingPairing)
                        router.pendingDeepLinkURI = nil
                    }
                }
        }
    }
}
