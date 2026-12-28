#if os(macOS)
@testable import AgentFlowData
@testable import AgentFlowDomain
@testable import AgentFlowFeatures
import AppKit
import SwiftUI
import XCTest

final class ScreenActionTokenStore: SecureTokenStore, @unchecked Sendable {
    private let lock = NSLock()
    private var tokens: [String: String] = [:]

    func saveToken(_ token: String, forKey key: String) throws { lock.withLock { tokens[key] = token } }
    func loadToken(forKey key: String) -> String? { lock.withLock { tokens[key] } }
    func deleteToken(forKey key: String) { lock.withLock { tokens[key] = nil } }
}

struct ScreenActionRequest: Sendable, Equatable {
    let route: String
    let host: String?
    let body: String
}

final class ScreenActionServer: @unchecked Sendable {
    typealias Reply = (status: Int, json: String)
    private let lock = NSLock()
    private var replies: [String: Reply] = [:]
    private var received: [ScreenActionRequest] = []
    private var held: [String: [@Sendable () -> Void]] = [:]

    func reply(_ route: String, status: Int = 200, _ json: String) {
        lock.withLock { replies[route] = (status, json) }
    }

    func hold(_ route: String) {
        lock.withLock { held[route] = [] }
    }

    func waiting(_ route: String) -> Int {
        lock.withLock { held[route]?.count ?? 0 }
    }

    func release(_ route: String) {
        lock.withLock { held.removeValue(forKey: route) ?? [] }.forEach { $0() }
    }

    func finish(_ request: URLRequest, _ action: @escaping @Sendable () -> Void) {
        let route = Self.hostRoute(request)
        let isHeld = lock.withLock {
            guard held[route] != nil else { return false }
            held[route]?.append(action)
            return true
        }
        if !isHeld { action() }
    }

    private static func hostRoute(_ request: URLRequest) -> String {
        "\(request.url?.host ?? "") \(request.httpMethod ?? "GET") \(request.url?.path ?? "")"
    }

    func requests(_ route: String) -> [ScreenActionRequest] {
        lock.withLock { received.filter { $0.route == route } }
    }

    func handle(_ request: URLRequest) -> Reply {
        let route = "\(request.httpMethod ?? "GET") \(request.url?.path ?? "")"
        let recorded = ScreenActionRequest(route: route, host: request.url?.host, body: Self.body(of: request))
        return lock.withLock {
            received.append(recorded)
            return replies[Self.hostRoute(request)] ?? replies[route] ?? (404, #"{"error":{"code":"not_found","message":"없는 경로"}}"#)
        }
    }

    private static func body(of request: URLRequest) -> String {
        if let body = request.httpBody { return String(decoding: body, as: UTF8.self) }
        guard let stream = request.httpBodyStream else { return "" }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            guard count > 0 else { return String(decoding: data, as: UTF8.self) }
            data.append(contentsOf: buffer.prefix(count))
        }
    }
}

final class ScreenActionURLProtocol: URLProtocol, @unchecked Sendable {
    nonisolated(unsafe) static var server: ScreenActionServer?

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func stopLoading() {}

    override func startLoading() {
        guard let server = Self.server, let url = request.url else {
            client?.urlProtocol(self, didFailWithError: URLError(.badURL))
            return
        }
        let reply = server.handle(request)
        if reply.status == 0 {
            client?.urlProtocol(self, didFailWithError: URLError(.notConnectedToInternet))
            return
        }
        let response = HTTPURLResponse(
            url: url,
            statusCode: reply.status,
            httpVersion: "HTTP/1.1",
            headerFields: ["Content-Type": "application/json"]
        )!
        nonisolated(unsafe) let loading = self
        server.finish(request) {
            loading.client?.urlProtocol(loading, didReceive: response, cacheStoragePolicy: .notAllowed)
            loading.client?.urlProtocol(loading, didLoad: Data(reply.json.utf8))
            loading.client?.urlProtocolDidFinishLoading(loading)
        }
    }
}

@MainActor
final class HostedScreen {
    private let window: NSWindow

    init(_ view: some View, colorScheme: ColorScheme = .light, width: CGFloat = 390, height: CGFloat = 1600) {
        Self.setAccessibilityTree(enabled: true)
        let host = NSHostingView(rootView: AnyView(view.environment(\.colorScheme, colorScheme)))
        window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled],
            backing: .buffered,
            defer: false
        )
        window.isReleasedWhenClosed = false
        window.contentView = host
        settle()
    }

    private static func setAccessibilityTree(enabled: Bool) {
        let setter = NSSelectorFromString("accessibilitySetValue:forAttribute:")
        guard NSApplication.shared.responds(to: setter) else { return XCTFail("접근성 트리를 바꿀 수 없습니다") }
        NSApplication.shared.perform(setter, with: NSNumber(value: enabled), with: "AXEnhancedUserInterface" as NSString)
    }

    func settle() {
        window.contentView?.layoutSubtreeIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
    }

    func show() {
        window.orderFrontRegardless()
        settle()
    }

    func element(_ id: String) -> NSAccessibilityElementProtocol? {
        elements().first { ($0 as AnyObject).accessibilityIdentifier?() == id }
    }

    func isEnabled(_ id: String) -> Bool {
        (element(id) as AnyObject?)?.isAccessibilityEnabled?() ?? false
    }

    func frame(_ id: String) -> NSRect? {
        (element(id) as AnyObject?)?.accessibilityFrame?()
    }

    var contentFrame: NSRect {
        window.contentRect(forFrameRect: window.frame)
    }

    @discardableResult
    func press(_ id: String) -> Bool {
        settle()
        guard let target = element(id) as AnyObject?, target.isAccessibilityEnabled?() == true else { return false }
        _ = target.accessibilityPerformPress?()
        settle()
        return true
    }

    func click(_ point: NSPoint) {
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            guard let event = NSEvent.mouseEvent(
                with: type,
                location: point,
                modifierFlags: [],
                timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber,
                context: nil,
                eventNumber: 0,
                clickCount: 1,
                pressure: type == .leftMouseDown ? 1 : 0
            ) else { return XCTFail("누르기 이벤트를 만들 수 없습니다") }
            window.sendEvent(event)
        }
        settle()
    }

    @discardableResult
    func press(label: String) -> Bool {
        settle()
        let target = elements().map { $0 as AnyObject }.first {
            $0.accessibilityLabel?() == label && $0.isAccessibilityEnabled?() == true
        }
        guard let target else { return false }
        _ = target.accessibilityPerformPress?()
        settle()
        return true
    }

    func shows(_ text: String) -> Bool {
        elements().contains {
            let element = $0 as AnyObject
            let value: (() -> Any?)? = element.accessibilityValue
            return element.accessibilityLabel?() == text || value?() as? String == text
        }
    }

    func identifiers() -> [String] {
        elements().compactMap { ($0 as AnyObject).accessibilityIdentifier?() }.filter { !$0.isEmpty }
    }

    func texts() -> [String] {
        elements().compactMap { $0 as? NSObject }.flatMap { object in
            ["accessibilityLabel", "accessibilityValue"].compactMap { key in
                object.responds(to: NSSelectorFromString(key)) ? object.value(forKey: key) as? String : nil
            }
        }
    }

    func close() {
        window.close()
        Self.setAccessibilityTree(enabled: false)
    }

    private func elements() -> [NSAccessibilityElementProtocol] {
        var found: [NSAccessibilityElementProtocol] = []
        var queue: [Any] = [window] + window.sheets
        while !queue.isEmpty {
            let next = queue.removeFirst()
            if let element = next as? NSAccessibilityElementProtocol { found.append(element) }
            queue += (next as AnyObject).accessibilityChildren?() ?? []
            if let table = next as? NSTableView {
                queue += (0..<table.numberOfRows).compactMap { table.rowView(atRow: $0, makeIfNecessary: true) }
            }
        }
        return found
    }
}

struct ScreenActionSigner: BiometricSigner {
    var failure: DomainError?
    var isHardwareSecureEnclaveAvailable: Bool { false }
    func existingPublicKey() -> String? { nil }
    func createKeyIfNeeded() throws -> String { "key" }
    func sign(payload: String, reason: String) async -> Result<String, DomainError> {
        failure.map { .failure($0) } ?? .success("signed")
    }
}

struct ScreenActionDesk {
    let server = ScreenActionServer()
    let api: AgentFlowAPIClient
    let profiles: RemoteProfileStore
    let repository: LiveAgentFlowRepository
    let profile: RemoteHostProfile

    init(scope: MobileScope = .standard) async throws {
        ScreenActionURLProtocol.server = server
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [ScreenActionURLProtocol.self]
        api = AgentFlowAPIClient(session: URLSession(configuration: configuration))
        profiles = RemoteProfileStore(tokenStore: ScreenActionTokenStore(), apiClient: api)
        for saved in await profiles.loadProfiles() { try await profiles.deleteProfile(id: saved.id) }
        profile = try Self.host("desk", scope: scope)
        try await profiles.saveProfile(profile, bearerToken: "desk-token")
        _ = try await profiles.selectProfile(id: profile.id)
        repository = LiveAgentFlowRepository(apiClient: api, profileStore: profiles, signer: ScreenActionSigner())
    }

    static func host(_ name: String, scope: MobileScope = .standard) throws -> RemoteHostProfile {
        RemoteHostProfile(
            id: "https://\(name).tail.ts.net",
            label: name,
            baseURL: try XCTUnwrap(URL(string: "https://\(name).tail.ts.net")),
            environmentId: "env-\(name)",
            scope: scope
        )
    }
}

@MainActor
func waitForScreen(
    _ message: String,
    file: StaticString = #filePath,
    line: UInt = #line,
    _ condition: @MainActor () -> Bool
) async {
    for _ in 0..<200 {
        if condition() { return }
        try? await Task.sleep(for: .milliseconds(10))
    }
    XCTFail("기다렸지만 바뀌지 않았습니다: \(message)", file: file, line: line)
}
#endif
