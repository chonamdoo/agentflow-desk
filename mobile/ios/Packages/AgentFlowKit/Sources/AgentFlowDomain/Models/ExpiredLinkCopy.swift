public enum ExpiredLinkCopy {
    public static let message = "연결이 만료됐어요. 다시 연결을 누르면 쓰던 글이 지워져요. 먼저 복사해 두세요."
    public static let reconnectScreenTitle = "연결이 만료됐어요"
    public static let reconnectScreenDetail = "다시 연결해 주세요."
    public static let reconnectScreenMessage = "\(reconnectScreenTitle). \(reconnectScreenDetail)"
    public static let reconnect = "다시 연결"
    public static let accessibilityLabel = "연결 만료, 다시 연결"
}

extension ConnectionState {
    public var isLinkExpired: Bool {
        activeProfile != nil && requiresRepair
    }
}
