import CoreGraphics
import Foundation

public enum SessionLockProbe {
    public static let screenLockedKey = "CGSSessionScreenIsLocked"

    public static func isSessionLocked() -> Bool {
        guard let dictionary = CGSessionCopyCurrentDictionary() as? [String: Any] else {
            return true
        }
        return isSessionLocked(dictionary: dictionary)
    }

    public static func isSessionLocked(dictionary: [String: Any]?) -> Bool {
        guard let dictionary else {
            return true
        }
        if let flag = dictionary[screenLockedKey] as? Bool {
            return flag
        }
        if let number = dictionary[screenLockedKey] as? NSNumber {
            return number.boolValue
        }
        return false
    }

    public static func ensureSessionUnlocked() throws {
        if isSessionLocked() {
            throw HelperError(
                code: .screenLocked,
                message: "macOS user session is locked"
            )
        }
    }
}
