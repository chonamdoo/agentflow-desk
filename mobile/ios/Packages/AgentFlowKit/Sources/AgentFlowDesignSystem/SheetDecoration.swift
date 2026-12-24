import SwiftUI

public struct SheetDecoration: Sendable {
    public let apply: @MainActor @Sendable (AnyView) -> AnyView

    public init(apply: @escaping @MainActor @Sendable (AnyView) -> AnyView) {
        self.apply = apply
    }
}

private struct SheetDecorationKey: EnvironmentKey {
    static let defaultValue: SheetDecoration? = nil
}

extension EnvironmentValues {
    public var sheetDecoration: SheetDecoration? {
        get { self[SheetDecorationKey.self] }
        set { self[SheetDecorationKey.self] = newValue }
    }
}
