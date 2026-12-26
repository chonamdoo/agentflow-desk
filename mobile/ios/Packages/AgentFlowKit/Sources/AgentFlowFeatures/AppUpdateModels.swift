import AgentFlowDomain
import Foundation
import Network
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
                "App Store에서 Nara를 여세요.",
                "업데이트를 누르고 설치가 끝나면 앱을 다시 여세요.",
                "버튼이 없다면 이 기기에 아직 배포되지 않았을 수 있어요."
            ]
        case .testFlight:
            return [
                "TestFlight에서 Nara를 여세요.",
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

    public static func detectChannel(
        isSimulator: Bool,
        isIOS: Bool,
        isDebug: Bool,
        receiptFilename: String?
    ) -> AppDistributionChannel {
        if isSimulator || !isIOS || isDebug {
            return .development
        }
        if receiptFilename == "sandboxReceipt" {
            return .testFlight
        }
        if receiptFilename == "receipt" {
            return .appStore
        }
        return .appStore
    }

    public static func detectChannel(bundle: Bundle = .main) -> AppDistributionChannel {
        #if targetEnvironment(simulator)
        return detectChannel(isSimulator: true, isIOS: true, isDebug: true, receiptFilename: nil)
        #elseif os(iOS)
        #if DEBUG
        return detectChannel(
            isSimulator: false,
            isIOS: true,
            isDebug: true,
            receiptFilename: bundle.appStoreReceiptURL?.lastPathComponent
        )
        #else
        return detectChannel(
            isSimulator: false,
            isIOS: true,
            isDebug: false,
            receiptFilename: bundle.appStoreReceiptURL?.lastPathComponent
        )
        #endif
        #else
        return detectChannel(isSimulator: false, isIOS: false, isDebug: true, receiptFilename: nil)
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

public enum AppUpdateFeedDecoder {
    private struct WirePayload: Decodable {
        let productId: String?
        let platform: String?
        let channel: String?
        let latestVersion: String?
        let latestBuild: String?
        let summary: String?
        let releaseNotes: [String]?
        let storeAvailability: String?
    }

    public static func decodeOfficialRelease(
        from data: Data,
        installed: InstalledAppIdentity,
        now: Date = Date()
    ) -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        guard let payload = try? JSONDecoder().decode(WirePayload.self, from: data) else {
            return .failure(.requestFailed("배포 정보 형식을 해석하지 못했어요."))
        }
        guard let rawProduct = payload.productId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawProduct.isEmpty,
              let rawPlatform = payload.platform?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawPlatform.isEmpty,
              let rawChannel = payload.channel?.trimmingCharacters(in: .whitespacesAndNewlines),
              let channel = AppDistributionChannel(rawValue: rawChannel) else {
            return .failure(
                .targetMismatch(
                    expected: "\(installed.productId)/\(installed.platform)/\(installed.channel.rawValue)",
                    actual: "\(payload.productId ?? "unknown")/\(payload.platform ?? "unknown")/\(payload.channel ?? "unknown")"
                )
            )
        }
        guard let latestVersion = payload.latestVersion?.trimmingCharacters(in: .whitespacesAndNewlines),
              !latestVersion.isEmpty else {
            return .failure(.unconfiguredFeed)
        }
        let availability = payload.storeAvailability
            .flatMap(StoreAvailabilityStatus.init(rawValue:)) ?? .unverified
        let metadata = OfficialReleaseMetadata(
            productId: rawProduct,
            platform: rawPlatform,
            channel: channel,
            latestVersion: latestVersion,
            latestBuild: payload.latestBuild,
            summary: payload.summary ?? "",
            releaseNotes: payload.releaseNotes ?? [],
            storeAvailability: availability,
            checkedAt: now
        )
        guard metadata.matches(installed: installed) else {
            return .failure(
                .targetMismatch(
                    expected: "\(installed.productId)/\(installed.platform)/\(installed.channel.rawValue)",
                    actual: "\(metadata.productId)/\(metadata.platform)/\(metadata.channel.rawValue)"
                )
            )
        }
        return .success(metadata)
    }
}

public enum SemanticVersionComparator {
    public enum PrereleaseIdentifier: Sendable, Equatable {
        case numeric(Int)
        case alphanumeric(String)
    }

    public struct ParsedVersion: Sendable, Equatable {
        public let core: [Int]
        public let prerelease: [PrereleaseIdentifier]
    }

    private static func isAsciiDigit(_ scalar: UnicodeScalar) -> Bool {
        scalar.value >= 48 && scalar.value <= 57
    }

    private static func isValidPrereleaseChar(_ scalar: UnicodeScalar) -> Bool {
        isAsciiDigit(scalar)
            || (scalar.value >= 65 && scalar.value <= 90)
            || (scalar.value >= 97 && scalar.value <= 122)
            || scalar.value == 45
    }

    private static func parseUnsignedStrict(_ segment: Substring) -> Int? {
        guard !segment.isEmpty else { return nil }
        if segment.count > 1 && segment.first == "0" {
            return nil
        }
        guard segment.unicodeScalars.allSatisfy(isAsciiDigit) else { return nil }
        return Int(segment)
    }

    public static func parse(_ raw: String) -> ParsedVersion? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let withoutPrefix = trimmed.hasPrefix("v") || trimmed.hasPrefix("V")
            ? String(trimmed.dropFirst())
            : trimmed
        guard !withoutPrefix.isEmpty else { return nil }

        let metaSplit = withoutPrefix.split(separator: "+", maxSplits: 1, omittingEmptySubsequences: false)
        if metaSplit.count == 2 {
            let metaParts = metaSplit[1].split(separator: ".", omittingEmptySubsequences: false)
            guard !metaParts.isEmpty else { return nil }
            for part in metaParts {
                guard !part.isEmpty, part.unicodeScalars.allSatisfy(isValidPrereleaseChar) else {
                    return nil
                }
            }
        }
        let beforeMeta = metaSplit[0]
        let preSplit = beforeMeta.split(separator: "-", maxSplits: 1, omittingEmptySubsequences: false)
        let corePart = preSplit[0]
        let coreSegments = corePart.split(separator: ".", omittingEmptySubsequences: false)
        guard !coreSegments.isEmpty else { return nil }

        var coreNumbers: [Int] = []
        coreNumbers.reserveCapacity(coreSegments.count)
        for seg in coreSegments {
            guard let num = parseUnsignedStrict(seg) else { return nil }
            coreNumbers.append(num)
        }

        var prereleaseIds: [PrereleaseIdentifier] = []
        if preSplit.count == 2 {
            let preParts = preSplit[1].split(separator: ".", omittingEmptySubsequences: false)
            guard !preParts.isEmpty else { return nil }
            for part in preParts {
                guard !part.isEmpty, part.unicodeScalars.allSatisfy(isValidPrereleaseChar) else {
                    return nil
                }
                if part.unicodeScalars.allSatisfy(isAsciiDigit) {
                    guard let num = parseUnsignedStrict(part) else { return nil }
                    prereleaseIds.append(.numeric(num))
                } else {
                    prereleaseIds.append(.alphanumeric(String(part)))
                }
            }
        }

        return ParsedVersion(core: coreNumbers, prerelease: prereleaseIds)
    }

    public static func parseCore(_ raw: String) -> [Int]? {
        parse(raw)?.core
    }

    public static func compare(
        latest: String,
        current: String,
        latestBuild: String? = nil,
        currentBuild: String? = nil
    ) -> ComparisonResult? {
        guard let lhs = parse(latest), let rhs = parse(current) else {
            return nil
        }
        let maxCount = max(lhs.core.count, rhs.core.count)
        for index in 0..<maxCount {
            let lVal = index < lhs.core.count ? lhs.core[index] : 0
            let rVal = index < rhs.core.count ? rhs.core[index] : 0
            if lVal != rVal {
                return lVal > rVal ? .orderedDescending : .orderedAscending
            }
        }

        switch (lhs.prerelease.isEmpty, rhs.prerelease.isEmpty) {
        case (true, false):
            return .orderedDescending
        case (false, true):
            return .orderedAscending
        case (false, false):
            let minPre = min(lhs.prerelease.count, rhs.prerelease.count)
            for idx in 0..<minPre {
                let lPre = lhs.prerelease[idx]
                let rPre = rhs.prerelease[idx]
                if lPre == rPre { continue }
                switch (lPre, rPre) {
                case (.numeric(let a), .numeric(let b)):
                    return a > b ? .orderedDescending : .orderedAscending
                case (.numeric, .alphanumeric):
                    return .orderedAscending
                case (.alphanumeric, .numeric):
                    return .orderedDescending
                case (.alphanumeric(let a), .alphanumeric(let b)):
                    return a > b ? .orderedDescending : .orderedAscending
                }
            }
            if lhs.prerelease.count != rhs.prerelease.count {
                return lhs.prerelease.count > rhs.prerelease.count ? .orderedDescending : .orderedAscending
            }
        case (true, true):
            break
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
            return "스토어 버전을 확인할 수 없어요"
        case .offline, .targetMismatch, .unreadableVersion, .requestFailed:
            return "버전을 확인하지 못했어요"
        }
    }

    public var detailKo: String {
        switch self {
        case .offline:
            return "현재 버전을 계속 사용할 수 있어요. 연결을 확인하고 다시 시도하세요."
        case .unconfiguredFeed:
            return "현재 버전을 계속 사용할 수 있어요. 이 빌드나 기기에서는 App Store 배포 정보를 확인할 수 없어요."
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

    public var releaseKey: String {
        "\(latestVersion)+\(latestBuild ?? "")"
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
        guard let releaseKey = availableSnapshot?.releaseKey else { return false }
        return deferredVersion == releaseKey
    }

    public var showsHomeNotice: Bool {
        guard alertsEnabled, let snapshot = availableSnapshot else { return false }
        return deferredVersion != snapshot.releaseKey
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
            guard case .checking = state.phase, generation == state.activeGeneration else {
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
                    if next.deferredVersion != snapshot.releaseKey {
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
            guard let releaseKey = state.availableSnapshot?.releaseKey else {
                return ReduceResult(state: state)
            }
            if state.deferredVersion == releaseKey {
                next.deferredVersion = nil
            } else {
                next.deferredVersion = releaseKey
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

public struct AppStoreLookupUpdateChecker: AppUpdateChecker {
    private struct LookupResponse: Decodable {
        let resultCount: Int?
        let results: [LookupResult]?
    }

    private struct LookupResult: Decodable {
        let bundleId: String?
        let version: String?
        let releaseNotes: String?
    }

    private let bundleId: String?
    private let countryCode: String?
    private let session: URLSession
    private let now: @Sendable () -> Date

    public init(
        bundleId: String? = Bundle.main.bundleIdentifier,
        countryCode: String? = Locale.current.region?.identifier,
        session: URLSession = .shared,
        now: @escaping @Sendable () -> Date = { Date() }
    ) {
        self.bundleId = bundleId
        self.countryCode = countryCode
        self.session = session
        self.now = now
    }

    public func checkForUpdates(installed: InstalledAppIdentity) async -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        guard installed.channel == .appStore else {
            return .failure(.unconfiguredFeed)
        }
        guard let rawBundleId = bundleId?.trimmingCharacters(in: .whitespacesAndNewlines),
              !rawBundleId.isEmpty else {
            return .failure(.unconfiguredFeed)
        }
        var components = URLComponents(string: "https://itunes.apple.com/lookup")
        var items = [URLQueryItem(name: "bundleId", value: rawBundleId)]
        if let country = Self.normalizedCountryCode(countryCode) {
            items.append(URLQueryItem(name: "country", value: country))
        }
        components?.queryItems = items
        guard let url = components?.url else {
            return .failure(.unconfiguredFeed)
        }

        var request = URLRequest(url: url)
        request.cachePolicy = .reloadIgnoringLocalCacheData
        request.timeoutInterval = 10
        request.setValue("application/json", forHTTPHeaderField: "Accept")

        do {
            let (data, response) = try await session.data(for: request)
            guard let http = response as? HTTPURLResponse else {
                return .failure(.requestFailed("App Store 응답 형식을 확인하지 못했어요."))
            }
            guard http.statusCode == 200 else {
                return .failure(.requestFailed("App Store 응답을 받지 못했어요 (HTTP \(http.statusCode))."))
            }
            return Self.decodeLookupResponse(
                data: data,
                expectedBundleId: rawBundleId,
                installed: installed,
                now: now()
            )
        } catch let error as URLError {
            switch error.code {
            case .notConnectedToInternet, .networkConnectionLost, .timedOut, .cannotFindHost, .cannotConnectToHost:
                return .failure(.offline)
            default:
                return .failure(.requestFailed("App Store에 연결하지 못했어요."))
            }
        } catch {
            return .failure(.requestFailed("App Store에 연결하지 못했어요."))
        }
    }

    static func decodeLookupResponse(
        data: Data,
        expectedBundleId: String,
        installed: InstalledAppIdentity,
        now: Date
    ) -> Result<OfficialReleaseMetadata, AppUpdateFailure> {
        guard let payload = try? JSONDecoder().decode(LookupResponse.self, from: data) else {
            return .failure(.requestFailed("App Store 응답을 해석하지 못했어요."))
        }
        guard (payload.resultCount ?? 0) > 0, let entry = payload.results?.first else {
            return .failure(.unconfiguredFeed)
        }
        let actualBundleId = entry.bundleId?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !actualBundleId.isEmpty,
              actualBundleId.caseInsensitiveCompare(expectedBundleId) == .orderedSame else {
            return .failure(.targetMismatch(expected: expectedBundleId, actual: actualBundleId.isEmpty ? "unknown" : actualBundleId))
        }
        let version = entry.version?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        guard !version.isEmpty, SemanticVersionComparator.parse(version) != nil else {
            return .failure(.unreadableVersion(latest: version.isEmpty ? "unknown" : version, current: installed.version))
        }
        let notes = (entry.releaseNotes ?? "")
            .split(whereSeparator: \.isNewline)
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        return .success(
            OfficialReleaseMetadata(
                productId: installed.productId,
                platform: installed.platform,
                channel: .appStore,
                latestVersion: version,
                latestBuild: nil,
                summary: "App Store에 \(version) 버전이 등록되어 있어요.",
                releaseNotes: notes,
                storeAvailability: .unverified,
                checkedAt: now
            )
        )
    }

    private static func normalizedCountryCode(_ raw: String?) -> String? {
        guard let trimmed = raw?.trimmingCharacters(in: .whitespacesAndNewlines).lowercased(),
              trimmed.count == 2,
              trimmed.unicodeScalars.allSatisfy({ $0.value >= 97 && $0.value <= 122 }) else {
            return nil
        }
        return trimmed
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

@MainActor
@Observable
public final class NetworkReachabilityObserver {
    public private(set) var isOnline: Bool = true
    private let monitor = NWPathMonitor()
    private let queue = DispatchQueue(label: "app.agentflow.reachability")

    public init() {
        monitor.pathUpdateHandler = { [weak self] path in
            let satisfied = path.status == .satisfied
            Task { @MainActor [weak self] in
                self?.isOnline = satisfied
            }
        }
        monitor.start(queue: queue)
    }

    deinit {
        monitor.cancel()
    }
}

public typealias AppUpdateStore = MviStore<AppUpdateState, AppUpdateIntent, AppUpdateEffect>

public enum AppUpdateStoreFactory {
    @MainActor
    public static func make(
        installed: InstalledAppIdentity = .current(),
        checker: any AppUpdateChecker = AppStoreLookupUpdateChecker(),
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
