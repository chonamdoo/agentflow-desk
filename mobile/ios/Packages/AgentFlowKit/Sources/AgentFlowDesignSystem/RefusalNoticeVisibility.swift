import SwiftUI

private struct HidesRefusalNoticesKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    public var hidesRefusalNotices: Bool {
        get { self[HidesRefusalNoticesKey.self] }
        set { self[HidesRefusalNoticesKey.self] = newValue }
    }
}
