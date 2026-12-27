import Foundation

public enum ProviderLoginAttemptState: String, Sendable, Equatable {
    case starting
    case awaitingUser = "awaiting_user"
    case verifying
    case succeeded
    case failed
    case cancelled
    case expired
    case unknown

    public var isTerminal: Bool {
        switch self {
        case .succeeded, .failed, .cancelled, .expired: return true
        case .starting, .awaitingUser, .verifying, .unknown: return false
        }
    }
}

public struct ProviderLoginAttempt: Sendable, Equatable {
    public let attemptId: String
    public let accountId: String
    public let state: ProviderLoginAttemptState
    public let isVerified: Bool
    public let expiresAt: Date?
    public let deviceUserCode: String?
    public let authorizationURL: URL?

    public init(
        attemptId: String,
        accountId: String,
        state: ProviderLoginAttemptState,
        isVerified: Bool = false,
        expiresAt: Date? = nil,
        deviceUserCode: String? = nil,
        authorizationURL: URL? = nil
    ) {
        self.attemptId = attemptId
        self.accountId = accountId
        self.state = state
        self.isVerified = isVerified
        self.expiresAt = expiresAt
        self.deviceUserCode = deviceUserCode
        self.authorizationURL = authorizationURL
    }

    public func replacingState(_ next: ProviderLoginAttemptState) -> ProviderLoginAttempt {
        ProviderLoginAttempt(attemptId: attemptId, accountId: accountId, state: next, expiresAt: expiresAt)
    }
}

public struct AccountRemovalImpact: Sendable, Equatable {
    public let projectNames: [String]
    public let automationNames: [String]
    public let runningTurns: Int
    public let pendingApprovals: Int

    public init(
        projectNames: [String] = [],
        automationNames: [String] = [],
        runningTurns: Int = 0,
        pendingApprovals: Int = 0
    ) {
        self.projectNames = projectNames
        self.automationNames = automationNames
        self.runningTurns = runningTurns
        self.pendingApprovals = pendingApprovals
    }

    public var isBlocked: Bool { runningTurns > 0 || pendingApprovals > 0 }
}

public enum AccountManagementPolicy {
    public static func canAddAccount(_ slice: ProviderFailoverSlice, multiAccountLoginAvailable: Bool) -> Bool {
        let capabilities = slice.capabilities
        guard slice.usesLogin, capabilities.officialLogin, capabilities.isolatedMultiProfile else { return false }
        return slice.allAccounts.isEmpty || (multiAccountLoginAvailable && capabilities.supportsMultiAccount)
    }

    public static func canManage(_ account: ProviderAccountItem) -> Bool {
        account.isSubscriptionCli
    }

    public static func canLogIn(_ account: ProviderAccountItem, capabilities: ProviderAccountCapabilities) -> Bool {
        canManage(account) && capabilities.officialLogin
    }

    public static func canLogOut(_ account: ProviderAccountItem, capabilities: ProviderAccountCapabilities) -> Bool {
        canManage(account) && capabilities.supportsIndividualLogout && account.isolationStatus != "host_shared"
    }

    public static func reordered(_ accounts: [ProviderAccountItem], moving accountId: String, by offset: Int) -> [String]? {
        guard accounts.allSatisfy(canManage),
              let from = accounts.firstIndex(where: { $0.id == accountId }) else { return nil }
        let to = from + offset
        guard accounts.indices.contains(to), to != from else { return nil }
        var ids = accounts.map(\.id)
        ids.swapAt(from, to)
        return ids
    }
}
