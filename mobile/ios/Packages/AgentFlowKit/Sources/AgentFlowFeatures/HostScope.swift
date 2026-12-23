@MainActor
struct HostScope {
    private let host: String?
    private let currentHost: @MainActor () -> String?

    init(_ currentHost: @escaping @MainActor () -> String?) {
        host = currentHost()
        self.currentHost = currentHost
    }

    var isCurrent: Bool {
        guard let host else { return false }
        return host == currentHost()
    }

    func limit<Value>(_ receive: @escaping @MainActor (Value) -> Void) -> @MainActor (Value) -> Void {
        { value in
            guard isCurrent else { return }
            receive(value)
        }
    }
}
