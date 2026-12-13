import AgentFlowDomain
import Foundation
import Observation

public enum AppDistributionChannel: String, Codable, Sendable, Equatable, CaseIterable {
    case appStore = "app_store"
    case testFlight = "testflight"
    case development = "development"

    public var displayName: String {
        switch self {
        case .appStore: return "App Store"
        case .testFlight: return "TestFlight"
        case .development: return "개발 빌드"
        }
    }

    public var guideButtonTitle: String {
        switch self {
        case .appStore: return "App Store 업데이트 안내"
        case .testFlight: return "TestFlight 업데이트 안내"
        case .development: return "배포 경로 업데이트 안내"
        }
    }

    public var sheetTitle: String {
        switch self {
        case .appStore: return "App Store에서 업데이트"
        case .testFlight: return "TestFlight에서 업데이트"
        case .development: return "배포 경로에서 업데이트"
        }
    }

    public var guideSteps: [String] {
        switch self {
        case .appStore:
            return [
                "App Store에서 AgentFlow를 여세요.",
                "업데이트를 누르고 설치가 끝나면 앱을 다시 여세요.",
                "버튼이 없다면 이 기기에 아직 배포되지 않았을 수 있어요."
            ]
        case .testFlight:
            return [
                "TestFlight에서 AgentFlow를 여세요.",
                "업데이트를 누르고 설치가 끝나면 앱을 다시 여세요.",
                "새 빌드가 보이지 않으면 아직 테스트 그룹에 배포되지 않았을 수 있어요."
            ]
        case .development:
            return [
                "이 기기에 앱을 설치한 배포 경로(Xcode 또는 내부 빌드)를 확인하세요.",
                "새 빌드를 설치한 뒤 앱을 다시 열어 버전을 확인하세요.",
                "개발 빌드에서는 App Store 자동 설치를 진행하지 않아요."
            ]
        }
    }
}

public struct InstalledAppIdentity: Sendable, Equatable {
    public static let iosProductId = "agentflow-ios"
    public static let iosPlatform = "ios"

    public let productId: String
    public let platform: String
    public let version: String
    public let build: String?
    public let channel: AppDistributionChannel

    public init(
        productId: String = InstalledAppIdentity.iosProductId,
        platform: String = InstalledAppIdentity.iosPlatform,
        version: String,
        build: String? = nil,
        channel: AppDistributionChannel
    ) {
        self.productId = productId
        self.platform = platform
        self.version = version
        self.build = build
        self.channel = channel
    }

    public var displayVersion: String {
        if let build, !build.isEmpty {
            return "\(version) (\(build))"
        }
        return version
    }

    public static func current(bundle: Bundle = .main) -> InstalledAppIdentity {
        let shortVersion = (bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let bundleVersion = (bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String)?
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let resolvedVersion = (shortVersion?.isEmpty == false ? shortVersion : nil) ?? "dev"
        let resolvedBuild = bundleVersion?.isEmpty == false ? bundleVersion : nil
        let channel = detectChannel(bundle: bundle)
        return InstalledAppIdentity(
            version: resolvedVersion,
            build: resolvedBuild,
            channel: channel
        )
    }

    public static func detectChannel(bundle: Bundle = .main) -> AppDistributionChannel {
        #if targetEnvironment(simulator)
        return .development
        #elseif os(iOS)
        if let receiptName = bundle.appStoreReceiptURL?.lastPathComponent {
            if receiptName == "sandboxReceipt" {
                return .testFlight
            }
            if receiptName == "receipt" {
                return .appStore
            }
        }
        #if DEBUG
        return .development
        #else
        return .appStore
        #endif
        #else
        return .development
        #endif
    }
}

public enum StoreAvailabilityStatus: String, Codable, Sendable, Equatable {
    case verifiedAvailable = "verified_available"
    case unverified = "unverified"
    case notYetRolledOut = "not_yet_rolled_out"

    public var badgeLabelKo: String? {
        switch self {
        case .verifiedAvailable: return nil
        case .unverified: return "스토어 가용성 미확인"
        case .notYetRolledOut: return "이 기기 미배포"
        }
    }

    public var guidanceNoteKo: String {
        switch self {
        case .verifiedAvailable:
            return "이 화면은 업데이트 절차를 안내하며 자동 다운로드나 설치를 진행하지 않습니다."
        case .unverified:
            return "이 기기의 스토어 배포 여부는 아직 확인되지 않았습니다. 앱에서 자동 설치를 진행하지 않으며 스토어에 업데이트 버튼이 보일 때 직접 설치하세요."
        case .notYetRolledOut:
            return "단계적 배포 중이어서 이 기기의 스토어에는 아직 표시되지 않을 수 있습니다. 자동 설치는 진행하지 않습니다."
        }
    }
}

public struct OfficialReleaseMetadata: Sendable, Equatable {
    public let productId: String
    public let platform: String
    public let channel: AppDistributionChannel
    public let latestVersion: String
    public let latestBuild: String?
    public let summary: String
    public let releaseNotes: [String]
    public let storeAvailability: StoreAvailabilityStatus
    public let checkedAt: Date

    public init(
        productId: String,
        platform: String,
        channel: AppDistributionChannel,
        latestVersion: String,
        latestBuild: String? = nil,
        summary: String,
        releaseNotes: [String] = [],
        storeAvailability: StoreAvailabilityStatus = .unverified,
        checkedAt: Date = Date()
    ) {
        self.productId = productId
        self.platform = platform
        self.channel = channel
        self.latestVersion = latestVersion
        self.latestBuild = latestBuild
        self.summary = summary
        self.releaseNotes = releaseNotes
        self.storeAvailability = storeAvailability
        self.checkedAt = checkedAt
    }

    public func matches(installed: InstalledAppIdentity) -> Bool {
        productId.caseInsensitiveCompare(installed.productId) == .orderedSame
            && platform.caseInsensitiveCompare(installed.platform) == .orderedSame
            && channel == installed.channel
    }
}

public enum SemanticVersionComparator {
    public static func parseCore(_ raw: String) -> [Int]? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let withoutPrefix = trimmed.hasPrefix("v") || trimmed.hasPrefix("V")
            ? String(trimmed.dropFirst())
            : trimmed
        let mainPart = withoutPrefix.split(separator: "-", maxSplits: 1).first.map(String.init) ?? withoutPrefix
        let withoutMeta = mainPart.split(separator: "+", maxSplits: 1).first.map(String.init) ?? mainPart
        let parts = withoutMeta.split(separator: ".")
        guard !parts.isEmpty else { return nil }
        var numbers: [Int] = []
        numbers.reserveCapacity(parts.count)
        for part in parts {
            guard let value = Int(part), value >= 0 else { return nil }
            numbers.append(value)
        }
        return numbers
    }

    public static func compare(
        latest: String,
        current: String,
        latestBuild: String? = nil,
        currentBuild: String? = nil
    ) -> ComparisonResult? {
        guard let lhs = parseCore(latest), let rhs = parseCore(current) else {
            return nil
        }
        let maxCount = max(lhs.count, rhs.count)
        for index in 0..<maxCount {
            let lVal = index < lhs.count ? lhs[index] : 0
            let rVal = index < rhs.count ? rhs[index] : 0
            if lVal != rVal {
                return lVal > rVal ? .orderedDescending : .orderedAscending
            }
        }
        if let latestBuild, let currentBuild,
           let lBuild = Int(latestBuild.trimmingCharacters(in: .whitespacesAndNewlines)),
           let rBuild = Int(currentBuild.trimmingCharacters(in: .whitespacesAndNewlines)),
           lBuild != rBuild {
            return lBuild > rBuild ? .orderedDescending : .orderedAscending
        }
        return .orderedSame
    }

    public static func isNewer(
        latest: String,
        current: String,
        latestBuild: String? = nil,
        currentBuild: String? = nil
    ) -> Bool? {
        guard let result = compare(
            latest: latest,
            current: current,
            latestBuild: latestBuild,
            currentBuild: currentBuild
        ) else {
            return nil
        }
        return result == .orderedDescending
    }
}

public enum AppUpdateFailure: Error, Sendable, Equatable {
    case offline
    case unconfiguredFeed
    case targetMismatch(expected: String, actual: String)
    case unreadableVersion(latest: String, current: String)
    case requestFailed(String)

    public var headlineKo: String {
        switch self {
        case .unconfiguredFeed:
            return "스토어 버전을 확인하지 못했어요"
        case .offline, .targetMismatch, .unreadableVersion, .requestFailed:
            return "버전을 확인하지 못했어요"
        }
    }

    public var detailKo: String {
        switch self {
        case .offline:
            return "현재 버전을 계속 사용할 수 있어요. 연결을 확인하고 다시 시도하세요."
        case .unconfiguredFeed:
            return "현재 버전을 계속 사용할 수 있어요. 공식 iOS 배포 정보 경로가 아직 연결되지 않아 이 기기에서 스토어 가용성을 확인할 수 없어요."
        case .targetMismatch:
            return "현재 버전을 계속 사용할 수 있어요. 이 기기의 플랫폼·채널과 맞지 않는 배포 정보는 적용하지 않았어요."
        case .unreadableVersion:
            return "현재 버전을 계속 사용할 수 있어요. 버전 형식을 비교하지 못해 상태를 확정하지 않았어요."
        case .requestFailed(let message):
            let clean = message.trimmingCharacters(in: .whitespacesAndNewlines)
            if clean.isEmpty {
                return "현재 버전을 계속 사용할 수 있어요. 연결을 확인하고 다시 시도하세요."
            }
            return "현재 버전을 계속 사용할 수 있어요. \(clean)"
        }
    }
}

public struct AppUpdateSnapshot: Sendable, Equatable {
    public let installed: InstalledAppIdentity
    public let latestVersion: String
    public let latestBuild: String?
    public let summary: String
    public let releaseNotes: [String]
    public let storeAvailability: StoreAvailabilityStatus
    public let checkedAt: Date

    public init(
        installed: InstalledAppIdentity,
        latestVersion: String,
        latestBuild: String? = nil,
        summary: String,
        releaseNotes: [String] = [],
        storeAvailability: StoreAvailabilityStatus = .unverified,
        checkedAt: Date = Date()
    ) {
        self.installed = installed
        self.latestVersion = latestVersion
        self.latestBuild = latestBuild
        self.summary = summary
        self.releaseNotes = releaseNotes
        self.storeAvailability = storeAvailability
        self.checkedAt = checkedAt
    }
}

public enum AppUpdatePhase: Sendable, Equatable {
    case idle
    case checking
    case current(AppUpdateSnapshot)
    case available(AppUpdateSnapshot)
    case error(AppUpdateFailure)
}

public struct AppUpdateState: Sendable, Equatable {
    public let installed: InstalledAppIdentity
    public var phase: AppUpdatePhase
    public var lastSuccessfulCheck: AppUpdateSnapshot?
    public var activeGeneration: Int
    public var alertsEnabled: Bool
    public var deferredVersion: String?
    public var releaseNotesExpanded: Bool
    public var guideSheetPresented: Bool

    public init(
        installed: InstalledAppIdentity = .current(),
        phase: AppUpdatePhase = .idle,
        lastSuccessfulCheck: AppUpdateSnapshot? = nil,
        activeGeneration: Int = 0,
        alertsEnabled: Bool = true,
        deferredVersion: String? = nil,
        releaseNotesExpanded: Bool = false,
        guideSheetPresented: Bool = false
    ) {
        self.installed = installed
        self.phase = phase
        self.lastSuccessfulCheck = lastSuccessfulCheck
        self.activeGeneration = activeGeneration
        self.alertsEnabled = alertsEnabled
        self.deferredVersion = deferredVersion
        self.releaseNotesExpanded = releaseNotesExpanded
        self.guideSheetPresented = guideSheetPresented
    }

    public var availableSnapshot: AppUpdateSnapshot? {
        if case .available(let snapshot) = phase {
            return snapshot
        }
        return nil
    }

    public var isDeferredForAvailableVersion: Bool {
        guard let latest = availableSnapshot?.latestVersion else { return false }
        return deferredVersion == latest
    }

    public var showsHomeNotice: Bool {
        guard alertsEnabled, let snapshot = availableSnapshot else { return false }
        return deferredVersion != snapshot.latestVersion
    }

    public var canStartCheck: Bool {
        phase != .checking
    }

    public var hasApplyGuideAction: Bool {
        availableSnapshot != nil
    }
}

public enum AppUpdateIntent: Sendable, Equatable {
    case check(isOnline: Bool)
    case received(Result<OfficialReleaseMetadata, AppUpdateFailure>, generation: Int)
    case toggleReleaseNotes
    case presentGuide
    case dismissGuide
    case toggleDeferCurrentVersion
    case setAlertsEnabled(Bool)
}

public enum AppUpdateEffect: Sendable, Equatable {
    case fetchRelease(installed: InstalledAppIdentity, generation: Int)
    case persistAlertsEnabled(Bool)
}

public struct AppUpdateReducer: MviReducer {
    public init() {}

    public func reduce(
        state: AppUpdateState,
        intent: AppUpdateIntent
    ) -> ReduceResult<AppUpdateState, AppUpdateEffect> {
        var next = state
        switch intent {
        case .check(let isOnline):
            guard state.canStartCheck else {
                return ReduceResult(state: state)
            }
            next.activeGeneration += 1
            let generation = next.activeGeneration
            next.guideSheetPresented = false
            if !isOnline {
                next.phase = .error(.offline)
                return ReduceResult(state: next)
            }
            next.phase = .checking
            return ReduceResult(
                state: next,
                effects: [.fetchRelease(installed: state.installed, generation: generation)]
            )

        case .received(let result, let generation):
            guard generation == state.activeGeneration else {
                return ReduceResult(state: state)
            }
            switch result {
            case .failure(let failure):
                next.phase = .error(failure)
                next.guideSheetPresented = false
                return ReduceResult(state: next)
            case .success(let metadata):
                guard metadata.matches(installed: state.installed) else {
                    next.phase = .error(
                        .targetMismatch(
                            expected: "\(state.installed.productId)/\(state.installed.platform)/\(state.installed.channel.rawValue)",
                            actual: "\(metadata.productId)/\(metadata.platform)/\(metadata.channel.rawValue)"
                        )
                    )
                    next.guideSheetPresented = false
                    return ReduceResult(state: next)
                }
                guard let newer = SemanticVersionComparator.isNewer(
                    latest: metadata.latestVersion,
                    current: state.installed.version,
                    latestBuild: metadata.latestBuild,
                    currentBuild: state.installed.build
                ) else {
                    next.phase = .error(
                        .unreadableVersion(
                            latest: metadata.latestVersion,
                            current: state.installed.version
                        )
                    )
                    next.guideSheetPresented = false
                    return ReduceResult(state: next)
                }
                let snapshot = AppUpdateSnapshot(
                    installed: state.installed,
                    latestVersion: metadata.latestVersion,
                    latestBuild: metadata.latestBuild,
                    summary: metadata.summary,
                    releaseNotes: metadata.releaseNotes,
                    storeAvailability: metadata.storeAvailability,
                    checkedAt: metadata.checkedAt
                )
                next.lastSuccessfulCheck = snapshot
                if newer {
                    if next.deferredVersion != snapshot.latestVersion {
                        next.deferredVersion = nil
                    }
                    next.phase = .available(snapshot)
                } else {
                    next.deferredVersion = nil
                    next.releaseNotesExpanded = false
                    next.guideSheetPresented = false
                    next.phase = .current(snapshot)
                }
                return ReduceResult(state: next)
            }

        case .toggleReleaseNotes:
            guard state.availableSnapshot != nil else {
                return ReduceResult(state: state)
            }
            next.releaseNotesExpanded.toggle()
            return ReduceResult(state: next)

        case .presentGuide:
            guard state.availableSnapshot != nil else {
                return ReduceResult(state: state)
            }
            next.guideSheetPresented = true
            return ReduceResult(state: next)

        case .dismissGuide:
            next.guideSheetPresented = false
            return ReduceResult(state: next)

        case .toggleDeferCurrentVersion:
            guard let latest = state.availableSnapshot?.latestVersion else {
                return ReduceResult(state: state)
            }
            if state.deferredVersion == latest {
                next.deferredVersion = nil
            } else {
                next.deferredVersion = latest
                next.guideSheetPresented = false
            }
            return ReduceResult(state: next)

        case .setAlertsEnabled(let enabled):
            next.alertsEnabled = enabled
            return ReduceResult(
                state: next,
                effects: [.persistAlertsEnabled(enabled)]
            )
        }
    }
}

public protocol AppUpdateChecker: Sendable {
    func checkForUpdates(installed: InstalledAppIdentity) async -> Result<OfficialReleaseMetadata, AppUpdateFailure>
}

public struct PendingContractAppUpdateChecker: AppUpdateChecker {
    public init() {}

    public func checkForUpdates(installed: InstalledAppIdentity) async -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        .failure(.unconfiguredFeed)
    }
}

public enum AppUpdatePreferences {
    public static let alertsEnabledKey = "app.updates.alertsEnabled"

    public static func loadAlertsEnabled(defaults: UserDefaults = .standard) -> Bool {
        if defaults.object(forKey: alertsEnabledKey) == nil {
            return true
        }
        return defaults.bool(forKey: alertsEnabledKey)
    }

    public static func saveAlertsEnabled(_ enabled: Bool, defaults: UserDefaults = .standard) {
        defaults.set(enabled, forKey: alertsEnabledKey)
    }
}

public typealias AppUpdateStore = MviStore<AppUpdateState, AppUpdateIntent, AppUpdateEffect>

public enum AppUpdateStoreFactory {
    @MainActor
    public static func make(
        installed: InstalledAppIdentity = .current(),
        checker: any AppUpdateChecker = PendingContractAppUpdateChecker(),
        defaults: UserDefaults = .standard,
        initialPhase: AppUpdatePhase = .idle
    ) -> AppUpdateStore {
        let alertsEnabled = AppUpdatePreferences.loadAlertsEnabled(defaults: defaults)
        return AppUpdateStore(
            initialState: AppUpdateState(
                installed: installed,
                phase: initialPhase,
                alertsEnabled: alertsEnabled
            ),
            reducer: AppUpdateReducer()
        ) { effect, dispatch in
            switch effect {
            case .fetchRelease(let identity, let generation):
                Task {
                    let result = await checker.checkForUpdates(installed: identity)
                    dispatch(.received(result, generation: generation))
                }
            case .persistAlertsEnabled(let enabled):
                AppUpdatePreferences.saveAlertsEnabled(enabled, defaults: defaults)
            }
        }
    }
}
