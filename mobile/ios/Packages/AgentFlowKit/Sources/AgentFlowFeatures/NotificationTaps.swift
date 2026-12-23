import AgentFlowDomain

public enum NotificationTap: Sendable, Equatable {
    case qa(QaPushNotificationPayload)
    case approval(AppLink)
    case workRequest(AppLink)

    public static func parse(identifier: String, userInfo: [AnyHashable: Any]) -> NotificationTap? {
        if let payload = QaPushNotificationPayload.parse(userInfo: userInfo) { return .qa(payload) }
        if let link = AppLink.workRequestNotification(identifier: identifier, userInfo: userInfo) { return .workRequest(link) }
        return AppLink.approvalNotification(identifier: identifier, userInfo: userInfo).map(NotificationTap.approval)
    }
}

@MainActor
public final class NotificationTapInbox {
    private var waiting: NotificationTap?
    private var handler: ((NotificationTap) -> Void)?

    public init() {}

    public func attach(_ handler: @escaping (NotificationTap) -> Void) {
        self.handler = handler
        if let tap = waiting {
            waiting = nil
            handler(tap)
        }
    }

    public func receive(_ tap: NotificationTap) {
        if let handler { handler(tap) } else { waiting = tap }
    }
}
