import AgentFlowDomain
import Foundation
#if canImport(UserNotifications)
import UserNotifications
#endif
#if canImport(AVFoundation)
import AVFoundation
#endif
#if canImport(UIKit)
import UIKit
#endif

/// This device's own preferences (읽어 주기, 조용한 시간). Local only; nothing is sent to the host.
public enum DevicePreferences {
    public static let readAloudKey = "agentflow.pref.readAloud.v1"
    public static let quietEnabledKey = "agentflow.pref.quiet.enabled.v1"
    public static let quietStartKey = "agentflow.pref.quiet.start.v1"
    public static let quietEndKey = "agentflow.pref.quiet.end.v1"

    public static func readAloud(_ defaults: UserDefaults = .standard) -> Bool {
        defaults.bool(forKey: readAloudKey)
    }

    public static func quietHours(_ defaults: UserDefaults = .standard) -> QuietHours {
        QuietHours(
            isEnabled: defaults.object(forKey: quietEnabledKey) as? Bool ?? true,
            startMinute: defaults.object(forKey: quietStartKey) as? Int ?? QuietHours.defaultStartMinute,
            endMinute: defaults.object(forKey: quietEndKey) as? Int ?? QuietHours.defaultEndMinute
        )
    }
}

#if canImport(AVFoundation)
public enum SpeechPlaybackState: Equatable, Sendable {
    case idle
    case speaking(text: String)
    case interrupted
    case stopped
}

@MainActor
public protocol SpeechSynthesizerDriver: AnyObject {
    var isSpeaking: Bool { get }
    var onFinished: (@MainActor (UInt64) -> Void)? { get set }
    func speak(_ text: String, language: String, token: UInt64)
    func stopImmediate()
}

private final class UtteranceStateBox: @unchecked Sendable {
    private let lock = NSLock()
    private var activeUtteranceId: ObjectIdentifier?
    private var activeToken: UInt64?

    func set(utteranceId: ObjectIdentifier, token: UInt64) {
        lock.lock()
        activeUtteranceId = utteranceId
        activeToken = token
        lock.unlock()
    }

    func clear() {
        lock.lock()
        activeUtteranceId = nil
        activeToken = nil
        lock.unlock()
    }

    func consume(matching utteranceId: ObjectIdentifier) -> UInt64? {
        lock.lock()
        defer { lock.unlock() }
        guard activeUtteranceId == utteranceId, let token = activeToken else {
            return nil
        }
        activeUtteranceId = nil
        activeToken = nil
        return token
    }
}

@MainActor
private final class LiveSpeechSynthesizerDriver: NSObject, SpeechSynthesizerDriver, AVSpeechSynthesizerDelegate {
    private let synthesizer = AVSpeechSynthesizer()
    private let activeState = UtteranceStateBox()
    var onFinished: (@MainActor (UInt64) -> Void)?

    override init() {
        super.init()
        synthesizer.delegate = self
    }

    var isSpeaking: Bool {
        synthesizer.isSpeaking
    }

    func speak(_ text: String, language: String, token: UInt64) {
        activeState.clear()
        if synthesizer.isSpeaking {
            synthesizer.stopSpeaking(at: .immediate)
        }
        let utterance = AVSpeechUtterance(string: text)
        utterance.voice = AVSpeechSynthesisVoice(language: language)
        activeState.set(utteranceId: ObjectIdentifier(utterance), token: token)
        synthesizer.speak(utterance)
    }

    func stopImmediate() {
        activeState.clear()
        synthesizer.stopSpeaking(at: .immediate)
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didFinish utterance: AVSpeechUtterance) {
        guard let token = activeState.consume(matching: ObjectIdentifier(utterance)) else { return }
        Task { @MainActor [weak self] in
            self?.onFinished?(token)
        }
    }

    nonisolated func speechSynthesizer(_ synthesizer: AVSpeechSynthesizer, didCancel utterance: AVSpeechUtterance) {
        guard let token = activeState.consume(matching: ObjectIdentifier(utterance)) else { return }
        Task { @MainActor [weak self] in
            self?.onFinished?(token)
        }
    }
}

#if os(iOS)
private final class SpeechPlaybackObserverBox: @unchecked Sendable {
    private var tokens: [NSObjectProtocol] = []

    init(
        onInterruptionBegan: @escaping @Sendable () -> Void,
        onRouteDisconnect: @escaping @Sendable () -> Void,
        onDidEnterBackground: @escaping @Sendable () -> Void
    ) {
        let center = NotificationCenter.default
        tokens.append(
            center.addObserver(
                forName: AVAudioSession.interruptionNotification,
                object: nil,
                queue: .main
            ) { notification in
                guard let rawType = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
                      let type = AVAudioSession.InterruptionType(rawValue: rawType),
                      type == .began else {
                    return
                }
                onInterruptionBegan()
            }
        )
        tokens.append(
            center.addObserver(
                forName: AVAudioSession.routeChangeNotification,
                object: nil,
                queue: .main
            ) { notification in
                guard let rawReason = notification.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt,
                      let reason = AVAudioSession.RouteChangeReason(rawValue: rawReason),
                      reason == .oldDeviceUnavailable else {
                    return
                }
                onRouteDisconnect()
            }
        )
        tokens.append(
            center.addObserver(
                forName: UIApplication.didEnterBackgroundNotification,
                object: nil,
                queue: .main
            ) { _ in
                onDidEnterBackground()
            }
        )
    }

    deinit {
        for token in tokens {
            NotificationCenter.default.removeObserver(token)
        }
    }
}
#endif

@MainActor
public final class SpeechReader {
    public static let shared = SpeechReader()
    private let driver: any SpeechSynthesizerDriver
    private var playbackToken: UInt64 = 0
    public private(set) var state: SpeechPlaybackState = .idle
    public private(set) var isRecordingSuppressed: Bool = false
    #if os(iOS)
    private var observerBox: SpeechPlaybackObserverBox?
    #endif

    public var isSpeaking: Bool {
        if case .speaking = state {
            return true
        }
        return false
    }

    public init(driver: (any SpeechSynthesizerDriver)? = nil) {
        let resolvedDriver = driver ?? LiveSpeechSynthesizerDriver()
        self.driver = resolvedDriver
        resolvedDriver.onFinished = { [weak self] token in
            guard let self, token == self.playbackToken else { return }
            if case .speaking = self.state {
                self.state = .idle
            }
        }
        #if os(iOS)
        if driver == nil {
            self.observerBox = SpeechPlaybackObserverBox(
                onInterruptionBegan: { [weak self] in
                    Task { @MainActor [weak self] in
                        self?.handleAudioInterruptionBegan()
                    }
                },
                onRouteDisconnect: { [weak self] in
                    Task { @MainActor [weak self] in
                        self?.handleAudioRouteDisconnect()
                    }
                },
                onDidEnterBackground: { [weak self] in
                    Task { @MainActor [weak self] in
                        self?.handleDidEnterBackground()
                    }
                }
            )
        }
        #endif
    }

    public func setRecordingActive(_ active: Bool) {
        isRecordingSuppressed = active
        if active && (isSpeaking || driver.isSpeaking) {
            playbackToken &+= 1
            driver.stopImmediate()
            state = .stopped
        }
    }

    public func speak(_ text: String) {
        let cleaned = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !cleaned.isEmpty, !isRecordingSuppressed else { return }
        playbackToken &+= 1
        let token = playbackToken
        if isSpeaking || driver.isSpeaking {
            driver.stopImmediate()
        }
        state = .speaking(text: cleaned)
        driver.speak(cleaned, language: "ko-KR", token: token)
    }

    public func stop() {
        let wasActive = isSpeaking || driver.isSpeaking
        playbackToken &+= 1
        driver.stopImmediate()
        if wasActive {
            state = .stopped
        }
    }

    public func handleAudioRouteDisconnect() {
        guard isSpeaking || driver.isSpeaking else { return }
        playbackToken &+= 1
        driver.stopImmediate()
        state = .interrupted
    }

    public func handleAudioInterruptionBegan() {
        guard isSpeaking || driver.isSpeaking else { return }
        playbackToken &+= 1
        driver.stopImmediate()
        state = .interrupted
    }

    public func handleDidEnterBackground() {
        guard isSpeaking || driver.isSpeaking else { return }
        playbackToken &+= 1
        driver.stopImmediate()
        state = .stopped
    }
}
#endif

/// Posts one local notification for each newly seen approval, in the fixed format
/// "봇 이름: 종류 승인 필요" (no amount, recipient or hash). Silent inside 조용한 시간.
/// The first observation only records what is already pending.
public actor ApprovalAlertService {
    private var seen: Set<String>?
    private let defaults: UserDefaults

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
    }

    public func observe(
        _ approvals: [ApprovalRequest], now: Date = Date(), isCurrent: @escaping @Sendable @MainActor () -> Bool = { true }
    ) async {
        let ids = Set(approvals.map(\.id))
        guard let previous = seen else {
            seen = ids
            return
        }
        let fresh = approvals.filter { !previous.contains($0.id) && !$0.isStoppedRunWithoutRecord }
        guard !fresh.isEmpty, !DevicePreferences.quietHours(defaults).contains(now) else {
            seen = previous.union(ids)
            return
        }
        guard await NotificationPermission.isAuthorized() else {
            seen = (seen ?? []).union(ids)
            return
        }
        guard await isCurrent() else { return }
        seen = (seen ?? []).union(ids)
        #if canImport(UserNotifications)
        let center = UNUserNotificationCenter.current()
        for approval in fresh {
            guard await isCurrent() else { return }
            let content = UNMutableNotificationContent()
            let action = approval.source == .sessionTool ? approval.authorityTool : Self.kindLabel(approval.actionClass)
            content.body = "\(approval.botName): \(action) 승인 필요"
            content.sound = .default
            let request = UNNotificationRequest(identifier: AppLink.localApprovalIdentifier(approval.id), content: content, trigger: nil)
            // A refused local alert has nothing the user could act on; the approval itself stays in the inbox.
            try? await center.add(request)
        }
        #endif
    }

    static func kindLabel(_ actionClass: ActionClass) -> String {
        switch actionClass {
        case .financial: return "결제"
        case .destructive: return "영구 삭제"
        case .send: return "발송"
        case .writeExternal: return "바깥 쓰기"
        case .publish: return "게시"
        case .credential: return "시크릿"
        case .shell: return "셸"
        case .afDelegate: return "작업 맡기기"
        default: return actionClass.rawValue
        }
    }
}

public protocol LocalAlertCenter: Sendable {
    func isAuthorized() async -> Bool
    func add(identifier: String, body: String, userInfo: [String: String]) async
    func deliveredIdentifiers() async -> [String]
    func remove(identifiers: [String]) async
}

#if canImport(UserNotifications)
public struct SystemAlertCenter: LocalAlertCenter {
    public init() {}

    public func isAuthorized() async -> Bool { await NotificationPermission.isAuthorized() }

    public func add(identifier: String, body: String, userInfo: [String: String]) async {
        let content = UNMutableNotificationContent()
        content.body = body
        content.userInfo = userInfo
        content.sound = .default
        try? await UNUserNotificationCenter.current().add(
            UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
        )
    }

    public func deliveredIdentifiers() async -> [String] {
        await UNUserNotificationCenter.current().deliveredNotifications().map(\.request.identifier)
    }

    public func remove(identifiers: [String]) async {
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: identifiers)
    }
}
#endif

public actor WorkRequestAlertService {
    private var seen: Set<String>?
    private let center: any LocalAlertCenter
    private let suiteName: String?

    public init(center: any LocalAlertCenter, suiteName: String? = nil) {
        self.center = center
        self.suiteName = suiteName
    }

    private var defaults: UserDefaults {
        suiteName.flatMap { UserDefaults(suiteName: $0) } ?? .standard
    }

    public func observe(
        _ requests: [NotificationItem], now: Date = Date(), isCurrent: @escaping @Sendable @MainActor () -> Bool = { true }
    ) async {
        let open = requests.filter { $0.isWorkRequest && $0.sessionId != nil }
        let ids = Set(open.map(\.id))
        let shown = Set(open.map { AppLink.workRequestIdentifier($0.id) })
        let answered = await center.deliveredIdentifiers().filter {
            $0.hasPrefix(AppLink.workRequestIdentifier("")) && !shown.contains($0)
        }
        guard await isCurrent() else { return }
        if !answered.isEmpty { await center.remove(identifiers: answered) }
        let authorized = await center.isAuthorized()
        guard await isCurrent() else { return }
        guard let previous = seen else {
            seen = ids
            return
        }
        guard authorized, !DevicePreferences.quietHours(defaults).contains(now) else { return }
        seen = previous.union(ids)
        for request in open where !previous.contains(request.id) {
            guard await isCurrent() else { return }
            await center.add(
                identifier: AppLink.workRequestIdentifier(request.id),
                body: request.isApproval ? "나눈 작업: 승인 필요" : "나눈 작업: 답변 필요",
                userInfo: ["sessionId": request.sessionId ?? "", "projectId": request.projectId ?? ""]
            )
        }
    }
}

#if canImport(UserNotifications)
public final class ForegroundAlertDelegate: NSObject, UNUserNotificationCenterDelegate, Sendable {
    private let onTap: @Sendable (String, [AnyHashable: Any]) -> Void

    public init(onTap: @escaping @Sendable (String, [AnyHashable: Any]) -> Void) {
        self.onTap = onTap
        super.init()
    }

    public func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        willPresent notification: UNNotification
    ) async -> UNNotificationPresentationOptions {
        [.banner, .sound]
    }

    public func userNotificationCenter(
        _ center: UNUserNotificationCenter,
        didReceive response: UNNotificationResponse
    ) async {
        let request = response.notification.request
        onTap(request.identifier, request.content.userInfo)
    }
}
#endif

/// Which notification ids the user has seen. Read state is local to this device.
public struct ReadNotificationStore: Sendable {
    private let key = "agentflow.notifications.readIds.v1"

    public init() {}

    public func load() -> Set<String> {
        Set(UserDefaults.standard.stringArray(forKey: key) ?? [])
    }

    public func save(_ ids: Set<String>) {
        UserDefaults.standard.set(Array(ids).sorted(), forKey: key)
    }
}

public enum NotificationPermission {
    /// Asks iOS for alert/badge/sound permission and reports whether it was granted.
    public static func request() async -> Bool {
        #if canImport(UserNotifications)
        let center = UNUserNotificationCenter.current()
        let granted = try? await center.requestAuthorization(options: [.alert, .badge, .sound])
        return granted ?? false
        #else
        return false
        #endif
    }

    public static func isAuthorized() async -> Bool {
        #if canImport(UserNotifications)
        let settings = await UNUserNotificationCenter.current().notificationSettings()
        return settings.authorizationStatus == .authorized || settings.authorizationStatus == .provisional
        #else
        return false
        #endif
    }
}

/// Holds the APNs device token iOS hands to the app delegate until the connected Desk has it.
/// The token is a device address, not a secret key, but it is never logged or shown.
public final class PushTokenCenter: @unchecked Sendable {
    public static let shared = PushTokenCenter()

    private let lock = NSLock()
    private var token: String?
    private var handler: (@Sendable (Result<String, DomainError>) -> Void)?

    public var currentToken: String? {
        lock.lock()
        defer { lock.unlock() }
        return token
    }

    /// Called with each new token or registration failure; replays a token that already arrived.
    public func observe(_ handler: @escaping @Sendable (Result<String, DomainError>) -> Void) {
        lock.lock()
        self.handler = handler
        let existing = token
        lock.unlock()
        if let existing { handler(.success(existing)) }
    }

    public func update(deviceToken: Data) {
        let hex = deviceToken.map { String(format: "%02x", $0) }.joined()
        lock.lock()
        token = hex
        let handler = handler
        lock.unlock()
        handler?(.success(hex))
    }

    public func fail(_ message: String) {
        lock.lock()
        let handler = handler
        lock.unlock()
        handler?(.failure(.networkFailure("푸시 토큰을 받지 못했습니다: \(message)")))
    }

    /// Asks iOS for an APNs token. Needs notification permission to have any visible effect.
    @MainActor
    public static func requestRemoteRegistration() {
        #if canImport(UIKit) && !os(watchOS)
        UIApplication.shared.registerForRemoteNotifications()
        #endif
    }
}
