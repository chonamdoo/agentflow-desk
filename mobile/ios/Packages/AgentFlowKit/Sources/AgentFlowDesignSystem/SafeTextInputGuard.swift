import SwiftUI

public enum SafeTextInput {
    public static func acceptsEdit(isLocked: Bool) -> Bool {
        !isLocked
    }

    public static func shouldClearFocus(isLocked: Bool) -> Bool {
        isLocked
    }

    public static func resolvedFocus<Field: Equatable>(
        current: Field?,
        isLocked: Bool
    ) -> Field? {
        shouldClearFocus(isLocked: isLocked) ? nil : current
    }

    public static func resolvedFocus(
        current: Bool,
        isLocked: Bool
    ) -> Bool {
        shouldClearFocus(isLocked: isLocked) ? false : current
    }

    @MainActor
    public static func binding(
        get: @escaping () -> String,
        set: @escaping (String) -> Void,
        isLocked: Bool
    ) -> Binding<String> {
        Binding(
            get: get,
            set: { next in
                guard acceptsEdit(isLocked: isLocked) else { return }
                set(next)
            }
        )
    }

    @MainActor
    public static func binding(_ source: Binding<String>, isLocked: Bool) -> Binding<String> {
        Binding(
            get: { source.wrappedValue },
            set: { next in
                guard acceptsEdit(isLocked: isLocked) else { return }
                source.wrappedValue = next
            }
        )
    }
}

private struct SafeTextInputLockModifier: ViewModifier {
    let isLocked: Bool
    let clearFocus: () -> Void

    func body(content: Content) -> some View {
        content
            .allowsHitTesting(!isLocked)
            .opacity(isLocked ? 0.6 : 1.0)
            .onChange(of: isLocked, initial: true) { _, locked in
                if SafeTextInput.shouldClearFocus(isLocked: locked) {
                    clearFocus()
                }
            }
    }
}

public extension View {
    func safeTextInputLocked(
        _ isLocked: Bool,
        clearFocus: @escaping () -> Void
    ) -> some View {
        modifier(SafeTextInputLockModifier(isLocked: isLocked, clearFocus: clearFocus))
    }
}
